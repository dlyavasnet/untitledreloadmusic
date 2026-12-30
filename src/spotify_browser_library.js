(() => {
    const grid = document.querySelector('nav [role="grid"]');
    if (!grid || !grid.querySelector('[id^="listrow-title-spotify:"]')) return null;
    const viewport = grid.closest('[data-overlayscrollbars-viewport]');
    const scan = window.__monoLibrary ||= {items: new Map(), complete: false, steps: 0};
    for (const node of grid.querySelectorAll('[id^="listrow-title-spotify:"]')) {
        const id = node.id.slice('listrow-title-'.length);
        if (!/^spotify:(artist|playlist|album):[a-zA-Z0-9]+$/.test(id)) continue;
        const img = node.closest('[role="row"]')?.querySelector('img');
        const art = img?.srcset?.split(',').map(s => s.trim().split(/\s+/))
            .sort((a,b) => parseInt(b[1]) - parseInt(a[1]))[0]?.[0] || img?.src;
        scan.items.set(id, {id, title:node.textContent.trim(), art});
    }
    if (!scan.complete && viewport && viewport.clientHeight > 0) {
        const end = viewport.scrollHeight - viewport.clientHeight;
        if (viewport.scrollTop >= end - 2 || ++scan.steps > 150) {
            scan.complete = true;
            viewport.scrollTop = 0;
        } else {
            viewport.scrollTop += viewport.clientHeight * 0.8;
        }
    } else {
        scan.complete = true;
    }
    return {items: [...scan.items.values()], scanning: !scan.complete};
})()
