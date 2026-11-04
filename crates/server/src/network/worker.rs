// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

//! Minimal Linux capture child. Namespace entry occurs in `nsenter` before this
//! executable starts; the API server never changes its own namespace or UID.
use super::*;

pub(crate) fn maybe_run() -> Option<Result<()>> {
    let args: Vec<_> = std::env::args().collect();
    if args.get(1).map(String::as_str) != Some("--capture-network-worker") {
        return None;
    }
    Some((|| {
        ensure!(
            (args.len() == 4 || (args.len() == 5 && args[4] == "--attachment")) && args[2] == "-i",
            "invalid capture worker arguments"
        );
        run(&args[3], args.len() == 5)
    })())
}

#[cfg(not(target_os = "linux"))]
fn run(_interface: &str, _attachment: bool) -> Result<()> {
    bail!("live bridge capture requires a Linux backend");
}

#[cfg(target_os = "linux")]
fn run(interface: &str, attachment: bool) -> Result<()> {
    use nix::libc;
    use std::{
        ffi::CString,
        io::Write,
        os::fd::{AsRawFd, FromRawFd, OwnedFd},
    };
    // Also terminate on abrupt backend death, where Rust destructors cannot run.
    // SAFETY: getppid/prctl use integer arguments only; no pointers are passed.
    let parent = unsafe { libc::getppid() };
    let parent_signal = unsafe { libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM) };
    ensure!(
        parent_signal == 0,
        "cannot bind capture lifetime to its backend: {}",
        std::io::Error::last_os_error()
    );
    ensure!(
        unsafe { libc::getppid() } == parent,
        "capture backend exited during startup"
    );
    ensure!(
        !interface.is_empty() && interface.len() < libc::IFNAMSIZ,
        "invalid capture interface name"
    );
    let interface = CString::new(interface)?;
    // SAFETY: NUL-terminated name lives through the libc call.
    let index = unsafe { libc::if_nametoindex(interface.as_ptr()) };
    ensure!(
        index != 0,
        "capture interface is unavailable: {}",
        std::io::Error::last_os_error()
    );
    // Protocol zero keeps reception disabled until bind selects one interface.
    // SAFETY: socket takes integer constants and returns a new descriptor.
    let fd = unsafe { libc::socket(libc::AF_PACKET, libc::SOCK_RAW | libc::SOCK_CLOEXEC, 0) };
    ensure!(
        fd >= 0,
        "cannot open packet socket in the network namespace: {}",
        std::io::Error::last_os_error()
    );
    // SAFETY: fd was just returned by socket and has no other owner.
    let socket = unsafe { OwnedFd::from_raw_fd(fd) };
    let address = libc::sockaddr_ll {
        sll_family: libc::AF_PACKET as u16,
        sll_protocol: u16::to_be(0x0003), // ETH_P_ALL, in network byte order
        sll_ifindex: index as i32,
        sll_hatype: 0,
        sll_pkttype: 0,
        sll_halen: 0,
        sll_addr: [0; 8],
    };
    // AF_PACKET uses sockaddr_ll binding (not SO_BINDTODEVICE). This also
    // avoids counting the same frame again on the bridge's member interfaces.
    // SAFETY: pointer and length describe the initialized sockaddr_ll struct.
    let bound = unsafe {
        libc::bind(
            socket.as_raw_fd(),
            (&address as *const libc::sockaddr_ll).cast(),
            std::mem::size_of_val(&address) as libc::socklen_t,
        )
    };
    ensure!(
        bound == 0,
        "cannot bind capture interface: {}",
        std::io::Error::last_os_error()
    );
    let membership = libc::packet_mreq {
        mr_ifindex: index as i32,
        mr_type: libc::PACKET_MR_PROMISC as u16,
        mr_alen: 0,
        mr_address: [0; 8],
    };
    // Promiscuous bridge membership includes forwarded unicast. The kernel
    // releases this socket's membership when the worker exits, even on SIGKILL.
    // SAFETY: pointer and length describe the initialized packet_mreq struct.
    let joined = unsafe {
        libc::setsockopt(
            socket.as_raw_fd(),
            libc::SOL_PACKET,
            libc::PACKET_ADD_MEMBERSHIP,
            (&membership as *const libc::packet_mreq).cast(),
            std::mem::size_of_val(&membership) as libc::socklen_t,
        )
    };
    ensure!(
        joined == 0,
        "cannot observe forwarded bridge frames: {}",
        std::io::Error::last_os_error()
    );
    let mut out = std::io::BufWriter::new(std::io::stdout().lock());
    out.write_all(&0xa1b2c3d4u32.to_le_bytes())?;
    out.write_all(&[2, 0, 4, 0, 0, 0, 0, 0, 0, 0, 0, 0])?;
    out.write_all(&(SNAPLEN as u32).to_le_bytes())?;
    out.write_all(&(if attachment { 147u32 } else { 1u32 }).to_le_bytes())?; // LINKTYPE_ETHERNET
    out.flush()?;
    let mut frame = [0u8; SNAPLEN];
    loop {
        // MSG_TRUNC returns the original wire length even when only the fixed
        // metadata prefix fits. Never access beyond min(length, SNAPLEN).
        // SAFETY: frame is a writable buffer of exactly the given length.
        let mut address: libc::sockaddr_ll = unsafe { std::mem::zeroed() };
        let mut address_len = std::mem::size_of_val(&address) as libc::socklen_t;
        let length = unsafe {
            libc::recvfrom(
                socket.as_raw_fd(),
                frame.as_mut_ptr().cast(),
                frame.len(),
                libc::MSG_TRUNC,
                (&mut address as *mut libc::sockaddr_ll).cast(),
                &mut address_len,
            )
        };
        if length < 0 {
            let error = std::io::Error::last_os_error();
            if error.kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            return Err(error).context("packet capture failed");
        }
        let captured = (length as usize).min(frame.len());
        let time = SystemTime::now().duration_since(UNIX_EPOCH)?;
        for value in [
            time.as_secs() as u32,
            time.subsec_micros(),
            captured as u32 + u32::from(attachment),
            length as u32 + u32::from(attachment),
        ] {
            out.write_all(&value.to_le_bytes())?;
        }
        if attachment {
            // Outgoing on a host TAP means delivery toward its VM. Incoming
            // means a frame emitted by that VM, regardless of Ethernet MAC.
            out.write_all(&[u8::from(address.sll_pkttype == libc::PACKET_OUTGOING)])?;
        }
        out.write_all(&frame[..captured])?;
        out.flush()?;
    }
}
