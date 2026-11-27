(() => {
    const send = window.ipc.postMessage.bind(window.ipc);
    const encode = JSON.stringify.bind(JSON);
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
    window.addEventListener("keydown", e => {
        if (e.isTrusted !== true || e.metaKey || e.isComposing) return;
        if (e.composedPath().some(node => node instanceof Element && (node.matches("input,textarea,select,form") || node.isContentEditable))) return;
        const k = e.keyCode;
        const handled = e.altKey ? !e.ctrlKey && (k === 37 || k === 39)
            : e.ctrlKey ? [84,87,9,76,70,82,187,189,107,109,96].includes(k) || (k >= 48 && k <= 57)
            : k === 116 || k === 122;
        if (!handled) return;
        e.preventDefault();
        e.stopImmediatePropagation();
        if (!e.repeat) send("__PREFIX__" + encode([k,e.ctrlKey,e.shiftKey,e.altKey]));
    }, true);
})();
