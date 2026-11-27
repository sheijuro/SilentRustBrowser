(() => {
    if (location.protocol !== "http:" && location.protocol !== "https:") return;
    const send = window.ipc.postMessage.bind(window.ipc);
    const limit = 512 * 1024;
    function iconBlob(bytes, mime) {
        const header = new DataView(bytes.buffer);
        if (bytes.length >= 6 && header.getUint32(0, true) === 0x00010000) {
            const count = header.getUint16(4, true);
            const end = 6 + 16 * count;
            if (end > bytes.length) return null;
            let best;
            for (let i = 6; i < end; i += 16) {
                const offset = header.getUint32(i + 12, true);
                const length = header.getUint32(i + 8, true);
                const score = (bytes[i] || 256) * (bytes[i + 1] || 256) * 65536 + header.getUint16(i + 6, true);
                if (length && offset >= end && offset + length <= bytes.length && (!best || score > best.score)) {
                    best = {i, offset, length, score};
                }
            }
            if (!best) return null;
            const directory = new Uint8Array(22);
            directory.set([0, 0, 1, 0, 1, 0]);
            directory.set(bytes.subarray(best.i, best.i + 12), 6);
            directory[18] = 22;
            return new Blob([directory, bytes.subarray(best.offset, best.offset + best.length)], {type: "image/x-icon"});
        }
        if (bytes.length >= 24 && header.getUint32(0) === 0x89504e47 &&
            (header.getUint32(16) > 1024 || header.getUint32(20) > 1024)) return null;
        return new Blob([bytes], {type: mime});
    }
    async function capture() {
        const pinterest = ["pinterest.com", "www.pinterest.com", "ru.pinterest.com"].includes(location.hostname);
        const rel = link => link.rel.toLowerCase().split(/\s+/);
        const links = [...document.querySelectorAll("link[rel][href]")]
            .filter(link => pinterest
                ? rel(link).includes("apple-touch-icon")
                : rel(link).some(value => value === "icon" || value === "apple-touch-icon"));
        const size = link => Math.max(0, ...link.sizes.value.split(/\s+/)
            .map(value => Number(value.split("x")[0]) || 0));
        links.sort((a, b) => Number(rel(b).includes("icon")) - Number(rel(a).includes("icon")) || size(b) - size(a));
        const candidates = links.slice(0, 7).map(link => link.href);
        if (!pinterest) candidates.push(new URL("/favicon.ico", location.origin).href);
        const signal = AbortSignal.timeout(5000);
        for (const candidate of new Set(candidates)) {
            try {
                const url = new URL(candidate);
                const inline = url.protocol === "data:" && /^data:image\//i.test(candidate);
                if (!inline && url.protocol !== "https:" && url.protocol !== "http:") continue;
                if (url.username || url.password || (inline && candidate.length > limit)) continue;
                const response = await fetch(url, {credentials: "same-origin", signal});
                if (!response.ok || !response.body) continue;
                let mime = response.headers.get("Content-Type")?.split(";")[0].trim() || "";
                if (!mime.startsWith("image/") && url.pathname.toLowerCase().endsWith(".svg")) mime = "image/svg+xml";
                if (mime.startsWith("text/")) continue;
                let length = 0;
                // Bound the response before buffering it as a Blob.
                const stream = response.body.pipeThrough(new TransformStream({
                    transform(chunk, controller) {
                        length += chunk.byteLength;
                        if (length > limit) controller.error(new Error("Icon response too large"));
                        else controller.enqueue(chunk);
                    }
                }));
                const downloaded = await new Response(stream).blob();
                if (!downloaded.size) continue;
                const blob = iconBlob(new Uint8Array(await downloaded.arrayBuffer()), mime);
                if (!blob) continue;
                const dataUrl = await new Promise((resolve, reject) => {
                    const reader = new FileReader();
                    reader.onload = () => resolve(reader.result);
                    reader.onerror = () => reject(reader.error);
                    reader.readAsDataURL(blob);
                });
                const image = new Image();
                image.src = dataUrl;
                await image.decode();
                const width = image.naturalWidth;
                const height = image.naturalHeight;
                if (!width || !height || width > 1024 || height > 1024) continue;
                const canvas = document.createElement("canvas");
                canvas.width = canvas.height = 64;
                const ctx = canvas.getContext("2d");
                if (!ctx) continue;
                const scale = 64 / Math.max(width, height);
                ctx.imageSmoothingQuality = "high";
                ctx.drawImage(image, (64 - width * scale) / 2, (64 - height * scale) / 2, width * scale, height * scale);
                send("__PREFIX__" + canvas.toDataURL("image/png"));
                break;
            } catch (_) {
                if (signal.aborted) break;
            }
        }
    }
    window.addEventListener("load", event => {
        if (event.isTrusted === true) void capture();
    }, {once: true});
})();
