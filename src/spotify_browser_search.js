(path, full) => {
    if (location.hostname !== 'open.spotify.com' || location.pathname !== path) return null;
    const main = document.querySelector('main');
    if (!main) return null;
    const image = img => {
        if (!img) return null;
        const best = img.srcset?.split(',').map(s => s.trim().split(/\s+/))
            .sort((a,b) => parseInt(b[1]) - parseInt(a[1]))[0]?.[0];
        return best || img.src;
    };
    const cards = [];
    const key = path.split('/').pop();
    const people = !full && (key === 'artists' || key === 'albums');
    for (const link of document.querySelectorAll('main a[href*="/artist/"], main a[href*="/album/"]')) {
        const match = link.pathname.match(/\/(artist|album)\/([a-zA-Z0-9]+)/);
        if (!match || !link.textContent.trim()) continue;
        const card = link.closest('[data-testid="card"], [data-encore-id="card"], [data-testid="top-result-card"], [data-testid="tracklist-row"]');
        // Track rows on a page of artists or albums are left from the search before it.
        if (people && card?.dataset.testid === 'tracklist-row') continue;
        cards.push({id:'spotify:'+match[1]+':'+match[2], title:link.textContent.trim(), art:card?.dataset.testid === 'tracklist-row' && match[1] === 'artist' ? null : image(card?.querySelector('img'))});
    }
    const read = row => {
        const link = row.querySelector('a[href*="/track/"]');
        const id = link?.getAttribute('href')?.match(/\/track\/([a-zA-Z0-9]+)/)?.[1];
        const time = row.innerText.match(/\b(\d+):(\d{2})\b/);
        return {
            id,
            title: link?.textContent?.trim(),
            artist: Array.from(row.querySelectorAll('a[href*="/artist/"]'), a => a.textContent.trim()).join(', '),
            art: image(row.querySelector('img')),
            duration: time ? Number(time[1]) * 60 + Number(time[2]) : 0
        };
    };
    const real = track => track.id && track.title;
    const tracks = full ? [] : Array.from(document.querySelectorAll('main [data-testid="tracklist-row"]'), read).filter(real);
    if (!full) {
        const since = window.__monoResultsSince ??= performance.now();
        const waited = performance.now() - since;
        const links = Array.from(document.querySelectorAll('main a[href*="/track/"], main a[href*="/artist/"], main a[href*="/album/"]'), a => a.pathname);
        const before = window.__monoOldResults;
        const old = before && before === links.join();
        // The old page may leave piece by piece.
        const leaving = before && new Set(before.split(',')).isSupersetOf(new Set(links));
        // For a moment a new page shows what the search before it would have found.
        const seen = path + ' ' + links.join();
        if (window.__monoSeen?.links !== seen) window.__monoSeen = {links: seen, since: performance.now()};
        const settled = performance.now() - window.__monoSeen.since > 500;
        const ready = settled && !leaving && (people ? cards.length > 0 : tracks.length > 0);
        if (!ready && waited > 3500 && sessionStorage.getItem('mono-reloaded') !== path) {
            // Now and then the page stays empty until it is loaded afresh.
            sessionStorage.setItem('mono-reloaded', path);
            location.reload();
            return null;
        }
        if (ready) sessionStorage.removeItem('mono-reloaded');
        if (!ready && waited <= 5000) return null;
        return old ? {cards:[], tracks:[], complete:true} : {cards, tracks, complete:true};
    }
    // A long list. Spotify draws the rows in sight and fetches them a moment later,
    // so rows are kept by their number and the first one missing is gone to next.
    // Suggestions below a playlist are in a grid of their own.
    const grid = main.querySelector('[role="grid"][aria-rowcount]');
    if (!grid) return {complete:false};
    const total = Number(grid.getAttribute('aria-rowcount'));
    if (total === 0 || total === 1 && !grid.querySelector('[data-testid="tracklist-row"]')) return {cards, tracks, complete:total === 0};
    const now = performance.now();
    let scan = window.__monoRows;
    if (!scan || scan.path !== path) scan = window.__monoRows = {path, rows:new Map(), sent:0, news:now, moved:0, first:0, height:56, high:0};
    const before = scan.rows.size;
    for (const row of grid.querySelectorAll('[data-testid="tracklist-row"]')) {
        const index = Number(row.closest('[aria-rowindex]')?.getAttribute('aria-rowindex'));
        if (!index) continue;
        if (row.offsetHeight > 20) scan.height = row.offsetHeight;
        const track = read(row);
        const old = scan.rows.get(index);
        // Pictures come after the text.
        if (!old || old.id !== track.id || !old.art && track.art) scan.rows.set(index, track);
        scan.high = Math.max(scan.high, index);
    }
    if (scan.rows.size !== before) scan.news = now;
    if (!scan.first && scan.rows.size) scan.first = Math.min(...scan.rows.keys());
    const list = () => [...scan.rows].sort((a, b) => a[0] - b[0]).map(([, track]) => track).filter(real);
    let missing = scan.first || 2;
    while (scan.rows.has(missing)) missing++;
    // The header may or may not count as a row, hence the second condition.
    const done = scan.first > 0 && (missing > total || scan.rows.size >= total);
    // A few rows may never come; what is here is still worth having.
    if (done || scan.rows.size > 0 && now - scan.news > 9000) {
        window.__monoRows = null;
        return {cards, tracks:list(), complete:true};
    }
    let viewport = grid.parentElement;
    while (viewport && !(viewport.scrollHeight > viewport.clientHeight + 4 &&
        /(auto|scroll)/.test(getComputedStyle(viewport).overflowY))) viewport = viewport.parentElement;
    viewport ||= document.scrollingElement;
    const box = viewport.getBoundingClientRect();
    const place = grid.getBoundingClientRect().top - box.top + (missing - (scan.first || 2)) * scan.height;
    // In sight: it is on its way. Waited for too long: a nudge makes Spotify ask again.
    if (place < 0 || place > viewport.clientHeight - scan.height * 2 || now - scan.news > 2500 && now - scan.moved > 2500) {
        scan.moved = now;
        viewport.scrollTop += place - scan.height * (now - scan.news > 2500 ? 1 + scan.rows.size % 7 : 1);
    }
    if (scan.rows.size && (!scan.sent || scan.rows.size - scan.sent >= 100)) {
        scan.sent = scan.rows.size;
        return {complete:false, tracks:list()};
    }
    return {complete:false};
}
