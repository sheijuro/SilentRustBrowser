(() => {
    const send = window.ipc.postMessage.bind(window.ipc);
    let lastSide = {button: -1, type: "", time: 0};
    function handle(event) {
        if (event.isTrusted !== true) return;
        const {button, type} = event;
        if (button === 3 || button === 4) {
            event.preventDefault();
            event.stopImmediatePropagation();
            if (type === "mousedown") return;
            const now = performance.now();
            if (lastSide.button === button && lastSide.type !== type && now - lastSide.time < 200) return;
            lastSide = {button, type, time: now};
            send("__PREFIX__" + (button === 3 ? "mouse:back" : "mouse:forward"));
            return;
        }
        if (type !== "auxclick" || button !== 1) return;
        const link = event.composedPath().find(node => node instanceof Element && node.matches("a[href]"));
        const target = link instanceof HTMLAnchorElement ? link.href : "";
        if (!/^https?:\/\//i.test(target)) return;
        event.preventDefault();
        event.stopImmediatePropagation();
        send("__PREFIX__mouse:middle:" + target);
    }
    for (const type of ["mousedown", "mouseup", "auxclick"]) {
        window.addEventListener(type, handle, {capture: true, passive: false});
    }
})();
