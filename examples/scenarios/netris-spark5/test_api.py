"""Exercise real curl/jq pipelines, response checks, and private authentication."""
import contextlib
import copy
import http.cookiejar
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import io
import ipaddress
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import threading
import unittest
from unittest.mock import patch

import api
import configure

HERE = Path(__file__).parent
NETWORKS = json.loads((HERE / 'networks.json').read_text())
SECRET = 'test-token-must-not-appear-in-transcript'


def inventory():
    vpcs, instances, prefixes, netris_vpcs, clusters = [], [], [], [], []
    for n in NETWORKS:
        vpcs.append(dict(id=n['nicoVpc'], name=n['name'], vni=n['vni'], status='Ready'))
        instances.append(dict(id=n['instance'], name=n['name'], vpcId=n['nicoVpc'], status='Ready'))
        prefixes.append(dict(id=n['prefix'], name=n['name'], vpcId=n['nicoVpc'],
                             prefix=n['cidr'], status='Ready'))
        netris_vpcs.append(dict(id=n['netrisVpc'], name=n['name'], vni=n['vni']))
        clusters.append(dict(id=n['cluster'], name=n['name'], vpc={'id': n['netrisVpc']},
                             state='active', servers=[{'name': name, 'shared': False}
                                                      for name in n['storageNames']]))
    return {
        '/nico/vpc?pageSize=100': vpcs,
        '/nico/instance?pageSize=100': instances,
        '/nico/vpc-prefix?pageSize=100': prefixes,
        '/netris/vpc': {'isSuccess': True, 'data': netris_vpcs},
        '/netris/server-cluster': {'isSuccess': True, 'data': clusters},
    }


@unittest.skipUnless(all(shutil.which(tool) for tool in ('bash', 'curl', 'jq')),
                     'requires bash, curl and jq')
class ApiCommandTests(unittest.TestCase):
    def setUp(self):
        self.rows = inventory()
        self.requests = []
        self.http_error = False
        self.cookie_auth = False
        self.writes = []
        owner = self

        class Handler(BaseHTTPRequestHandler):
            def do_PATCH(self):
                body = json.loads(self.rfile.read(int(self.headers['Content-Length'])))
                owner.writes.append((self.path, body))
                self.do_GET()

            def do_GET(self):
                owner.requests.append(self.path)
                authenticated = (self.headers.get('Host') == 'netris.fixture.test'
                                 and self.headers.get('Cookie') == 'session=' + SECRET
                                 if owner.cookie_auth else
                                 self.headers.get('Authorization') == 'Bearer ' + SECRET)
                if not authenticated:
                    self.send_error(401)
                    return
                if owner.http_error:
                    self.send_error(503)
                    return
                self.send_response(200)
                self.send_header('Content-Type', 'application/json')
                self.end_headers()
                self.wfile.write(json.dumps(owner.rows[self.path]).encode())

            def log_message(self, *_):
                pass

        self.server = ThreadingHTTPServer(('127.0.0.1', 0), Handler)
        self.thread = threading.Thread(target=self.server.serve_forever, daemon=True)
        self.thread.start()
        self.addCleanup(self.close_server)
        self.temporary = tempfile.TemporaryDirectory()
        self.addCleanup(self.temporary.cleanup)
        self.auth = Path(self.temporary.name) / 'curl.conf'
        self.auth.write_text('header = "Authorization: Bearer ' + SECRET + '"\nnoproxy = "*"\n')
        self.auth.chmod(0o600)
        base = 'http://127.0.0.1:' + str(self.server.server_port)
        with patch.object(api, 'NICO', base + '/nico'), patch.object(api, 'NETRIS', base + '/netris'):
            self.queries = api.queries(NETWORKS)

    def close_server(self):
        self.server.shutdown()
        self.server.server_close()
        self.thread.join(timeout=5)

    def run_query(self, mode):
        code = ('import api,json,sys; response=api.run_query(sys.argv[1],sys.argv[2]); '
                'api.validate_response(sys.argv[3],response,json.loads(sys.argv[4])); print("CHECK_PASSED")')
        return subprocess.run([sys.executable, '-c', code, self.queries[mode], str(self.auth),
                               mode, json.dumps(NETWORKS)],
                              env=dict(os.environ, PYTHONPATH=str(HERE.resolve())),
                              capture_output=True, text=True, timeout=15)

    def test_all_queries_execute_and_show_source_without_expanding_credentials(self):
        for mode in self.queries:
            with self.subTest(mode=mode):
                result = self.run_query(mode)
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertIn(self.queries[mode].strip(), result.stderr)
                self.assertIn('CHECK_PASSED', result.stdout)
                self.assertIn(NETWORKS[0]['name'], result.stdout)
                self.assertNotIn(SECRET, result.stdout + result.stderr)
                self.assertNotIn(str(self.auth), result.stdout + result.stderr)
        self.assertEqual(set(self.requests), set(self.rows))

    def test_curl_failure_cannot_be_hidden_by_jq_success(self):
        self.http_error = True
        result = self.run_query('nico-vpcs')
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('503', result.stderr)
        self.assertIn('API command failed', result.stderr)
        self.assertNotIn('CHECK_PASSED', result.stdout)

    def test_host_configuration_executes_one_real_patch_per_host(self):
        for n in NETWORKS:
            path = '/nico/instance/' + n['instance']
            self.rows[path] = dict(name=n['name'], vpcId=n['nicoVpc'], status='Ready',
                interfaces=[dict(vpcPrefixId=n['prefix'], ipAddresses=[str(ipaddress.ip_network(n['cidr']).network_address + 1)], status='Ready')])
            with patch.object(api, 'NICO', f'http://127.0.0.1:{self.server.server_port}/nico'):
                source = configure.host_command(n)
            code = ('import api,configure,json,sys; r=api.run_query(sys.argv[1],sys.argv[2]); '
                    'configure.validate_host(r,json.loads(sys.argv[3]),ready=False)')
            result = subprocess.run([sys.executable, '-c', code, source, str(self.auth), json.dumps(n)],
                env=dict(os.environ, PYTHONPATH=str(HERE.resolve())),
                capture_output=True, text=True, timeout=15)
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertIn('--request PATCH', result.stderr)
            self.assertIn(n['prefix'], result.stderr)
            self.assertNotIn(SECRET, result.stdout + result.stderr)
            self.assertIn(n['nicoVpc'], result.stdout)
        self.assertEqual(self.writes, [('/nico/instance/' + n['instance'],
            {'interfaces': [{'vpcPrefixId': n['prefix'], 'isPhysical': True}]}) for n in NETWORKS])

    def test_assertions_check_the_response_actually_displayed(self):
        self.rows['/nico/vpc?pageSize=100'][0]['vni'] = 99
        result = self.run_query('nico-vpcs')
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('"vni": 99', result.stdout)
        self.assertIn('API VNI differs', result.stderr)
        self.assertNotIn('CHECK_PASSED', result.stdout)

    def test_netris_loopback_session_works_with_custom_ingress_host(self):
        self.cookie_auth = True
        cookies = http.cookiejar.CookieJar()
        cookies.set_cookie(http.cookiejar.Cookie(
            version=0, name='session', value=SECRET, port=None, port_specified=False,
            domain='127.0.0.1', domain_specified=False, domain_initial_dot=False,
            path='/', path_specified=True, secure=False, expires=None, discard=True,
            comment=None, comment_url=None, rest={}))
        session = (None, {'Host': 'netris.fixture.test'}, cookies)
        base = 'http://127.0.0.1:' + str(self.server.server_port) + '/netris'
        with patch.object(api.configuration, 'netris_session', return_value=session), \
                patch.object(api, 'NETRIS', base):
            self.auth = api.curl_auth('netris-vpcs', Path(self.temporary.name))
        self.assertEqual(self.auth.stat().st_mode & 0o777, 0o600)
        result = self.run_query('netris-vpcs')
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn('CHECK_PASSED', result.stdout)
        self.assertNotIn(SECRET, result.stdout + result.stderr)

    def test_missing_resource_and_shared_storage_fail(self):
        self.rows['/nico/instance?pageSize=100'].pop()
        result = self.run_query('nico-instances')
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('Expected both demo resources', result.stderr)
        self.rows['/netris/server-cluster']['data'][0]['servers'][0]['shared'] = True
        result = self.run_query('netris-clusters')
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('storage membership differs', result.stderr)


class CredentialLifecycleTests(unittest.TestCase):
    def test_private_auth_directory_is_removed_after_success_or_failure(self):
        for failure in (False, True):
            paths = []

            def auth(mode, directory):
                paths.append(directory)
                path = directory / 'curl.conf'
                path.write_text(SECRET)
                return path

            response = copy.deepcopy(inventory()['/nico/vpc?pageSize=100'])
            with self.subTest(failure=failure), \
                    patch.object(sys, 'argv', ['api.py', 'nico-vpcs', '--networks', json.dumps(NETWORKS)]), \
                    patch.object(api.signal, 'signal'), \
                    patch.object(api, 'curl_auth', side_effect=auth), \
                    patch.object(api, 'run_query', return_value=response,
                                 side_effect=RuntimeError('curl failed') if failure else None), \
                    contextlib.redirect_stdout(io.StringIO()):
                if failure:
                    with self.assertRaisesRegex(RuntimeError, 'curl failed'):
                        api.main()
                else:
                    api.main()
            self.assertEqual(len(paths), 1)
            self.assertFalse(paths[0].exists())


if __name__ == '__main__':
    unittest.main()
