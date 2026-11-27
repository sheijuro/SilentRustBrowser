/// Runs inside web pages only. The browser interface is drawn by egui.
pub const SCRIPT: &str = r#"
(() => {
    'use strict';
    const trackerHosts = [
        'doubleclick.net', 'googlesyndication.com', 'google-analytics.com',
        'adservice.google.com', 'analytics.yahoo.com', 'mc.yandex.ru'
    ];
    const blocked = (input) => {
        try {
            const address = input instanceof Request ? input.url : input;
            const { hostname } = new URL(address, document.baseURI);
            return trackerHosts.some(host => hostname === host || hostname.endsWith('.' + host));
        } catch (_) { return false; }
    };
    const fetchOriginal = window.fetch;
    window.fetch = function (resource, ...options) {
        if (blocked(resource)) return Promise.reject(new TypeError('Tracker blocked'));
        return Reflect.apply(fetchOriginal, this, [resource, ...options]);
    };
    const openOriginal = XMLHttpRequest.prototype.open;
    XMLHttpRequest.prototype.open = function (method, resource, ...options) {
        if (blocked(resource)) throw new DOMException('Tracker blocked', 'NetworkError');
        return Reflect.apply(openOriginal, this, [method, resource, ...options]);
    };
    const beaconOriginal = Navigator.prototype.sendBeacon;
    if (beaconOriginal) {
        Navigator.prototype.sendBeacon = function (resource, ...options) {
            return !blocked(resource) && Reflect.apply(beaconOriginal, this, [resource, ...options]);
        };
    }
    const installStyle = () => {
        if (!document.documentElement) return false;
        // A style installed at document start also matches later DOM additions.
        const root = document.documentElement;
        const style = document.createElementNS('http://www.w3.org/1999/xhtml', 'style');
        style.textContent = [
            'ins.adsbygoogle', '[id^="google_ads_"]', '[id^="div-gpt-ad"]',
            'iframe[src*="://ad.doubleclick.net/"]',
            'iframe[src*="://googleads.g.doubleclick.net/"]'
        ].join(',') + '{display:none!important}';
        root.appendChild(style);
        return true;
    };
    if (!installStyle()) {
        const observer = new MutationObserver(() => {
            if (installStyle()) observer.disconnect();
        });
        observer.observe(document, { childList: true });
    }
})();
"#;
