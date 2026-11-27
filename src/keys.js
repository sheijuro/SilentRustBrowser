(() => {
    const send = window.ipc.postMessage.bind(window.ipc);

    let lastZoom = -Infinity;
    window.addEventListener("wheel", e => {
        if (e.isTrusted !== true || !e.ctrlKey || e.deltaY === 0) return;
        e.preventDefault();
        const now = performance.now();
        if (now - lastZoom >= 45) {
            lastZoom = now;
            send("__PREFIX__" + (e.deltaY < 0 ? "zoom_in" : "zoom_out"));
        }
    }, {capture: true, passive: false});
})();
