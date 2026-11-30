// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

(() => {
    const raf = window.requestAnimationFrame.bind(window);
    window.graphPerf = {frames: [], cadence: [], uploads: 0, draws: 0,
        getErrors: 0, getErrorMs: 0, phase: '', raf, renderer: null,
        gl: null, contextLosses: 0};
    let lastTick;
    function tick(time) {
        if (graphPerf.phase && lastTick) graphPerf.cadence.push({
            phase: graphPerf.phase, start: lastTick, end: time, ms: time - lastTick
        });
        lastTick = time;
        raf(tick);
    }
    raf(tick);
    window.requestAnimationFrame = callback => raf(time => {
        const draws = graphPerf.draws, errors = graphPerf.getErrors;
        const errorMs = graphPerf.getErrorMs;
        const start = performance.now();
        callback(time);
        const end = performance.now();
        if (graphPerf.phase) graphPerf.frames.push({
            phase: graphPerf.phase, start, end, ms: end - start,
            rendered: graphPerf.draws > draws, drawCalls: graphPerf.draws - draws,
            getErrors: graphPerf.getErrors - errors,
            getErrorMs: graphPerf.getErrorMs - errorMs
        });
    });
    for (const type of [WebGLRenderingContext, WebGL2RenderingContext]) {
        for (const name of ['texImage2D', 'texSubImage2D', 'drawElements',
            'drawElementsInstanced', 'drawArrays', 'drawArraysInstanced', 'getError']) {
            const original = type.prototype[name];
            if (!original) continue;
            type.prototype[name] = function(...args) {
                if (name.startsWith('draw')) {
                    graphPerf.draws++;
                    if (!graphPerf.renderer) {
                        graphPerf.gl = this;
                        this.canvas.addEventListener('webglcontextlost', () => graphPerf.contextLosses++);
                        const ext = this.getExtension('WEBGL_debug_renderer_info');
                        graphPerf.renderer = ext ? this.getParameter(ext.UNMASKED_RENDERER_WEBGL) : this.getParameter(this.RENDERER);
                    }
                } else if (graphPerf.phase && name !== 'getError') graphPerf.uploads++;
                if (name === 'getError' && graphPerf.phase) {
                    const start = performance.now();
                    const result = original.apply(this, args);
                    graphPerf.getErrors++;
                    graphPerf.getErrorMs += performance.now() - start;
                    return result;
                }
                return original.apply(this, args);
            };
        }
    }
    // Wgpu uses WebGPU when an adapter is available, and WebGL2 otherwise.
    if (typeof GPURenderPassEncoder !== 'undefined') {
        for (const name of ['draw', 'drawIndexed']) {
            const original = GPURenderPassEncoder.prototype[name];
            GPURenderPassEncoder.prototype[name] = function(...args) {
                graphPerf.draws++;
                graphPerf.renderer = 'WebGPU';
                return original.apply(this, args);
            };
        }
    }
})();
