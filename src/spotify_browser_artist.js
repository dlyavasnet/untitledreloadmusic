(path) => {
    // The page of an artist, or the discography behind it. Null while it is on its way.
    if (location.hostname !== 'open.spotify.com' || location.pathname !== path) return null;
    const main = document.querySelector('main');
    const page = main?.querySelector('[data-testid="artist-page"]');
    const now = performance.now();
    if (window.__monoArtist?.path !== path) window.__monoArtist = {path, since: now, releases: new Map(), news: now, moved: now};
    const work = window.__monoArtist;
    // The address changes before the page does.
    if (!page || page.dataset.testUri !== 'spotify:artist:' + path.split('/')[2]) return null;
    const large = src => src?.replace(/ab67616d0000[0-9a-f]{4}/, 'ab67616d0000b273') || null;
    const read = row => {
        const link = row.querySelector('a[href*="/track/"]');
        const time = row.innerText.match(/\b(\d+):(\d{2})\b(?![\s\S]*\d:\d{2})/);
        return {
            id: link?.pathname.split('/track/')[1],
            title: link?.textContent.trim(),
            artist: Array.from(row.querySelectorAll('a[href*="/artist/"]'), a => a.textContent.trim()).join(', '),
            art: large(row.querySelector('img')?.src),
            duration: time ? Number(time[1]) * 60 + Number(time[2]) : 0
        };
    };
    if (!path.includes('/discography/')) {
        const list = page.querySelector('[data-testid="track-list"]');
        const rows = list ? Array.from(list.querySelectorAll('[data-testid="tracklist-row"]')) : [];
        const waited = now - work.since;
        if (!rows.length && waited < 7000) return null;
        // Five tracks are shown; the button under them brings five more.
        const more = list?.parentElement?.parentElement?.querySelector(':scope > button');
        if (rows.length) work.first ??= now;
        if (rows.length === 5 && more && !work.asked) {
            work.asked = true;
            more.click();
            return null;
        }
        if (rows.length === 5 && now - work.first < 1500) return null;
        const header = page.querySelector('[data-testid="entity-header"]');
        const title = header?.querySelector('[data-testid="adaptiveEntityTitle"]');
        // The number is there twice, rounded and whole.
        const numbers = Array.from(header?.querySelectorAll('span') || [])
            .filter(node => !node.children.length && !title?.contains(node) && /\d/.test(node.textContent))
            .map(node => node.textContent.trim())
            .sort((a, b) => b.replace(/\D/g, '').length - a.replace(/\D/g, '').length);
        const wide = Array.from(page.querySelectorAll('[style*="background-image"]'), node => node.getAttribute('style').match(/url\("?([^")]+)/)?.[1]).find(Boolean);
        window.__monoArtist = null;
        return {complete: true, name: title?.textContent.trim(), listeners: numbers[0] || null, banner: wide || null,
            tracks: rows.map(read).filter(track => track.id && track.title)};
    }
    let waiting = false;
    let grid;
    for (const date of page.querySelectorAll('[data-testid="release-date"]')) {
        let box = date;
        while (box !== page && !box.querySelector('[role="grid"]')) box = box.parentElement;
        const link = box.querySelector('a[href*="/album/"]');
        if (box === page || !link) continue;
        grid = box.querySelector('[role="grid"]');
        const id = 'spotify:album:' + link.pathname.split('/album/')[1];
        if (!work.releases.has(id)) work.news = now;
        const release = work.releases.get(id) || {id, title: link.textContent.trim(), date: date.textContent.trim(), rows: new Map()};
        release.size = Math.max(0, Number(grid.getAttribute('aria-rowcount')) - 1);
        release.art = large(box.querySelector('img')?.src) || release.art;
        for (const row of grid.querySelectorAll('[data-testid="tracklist-row"]')) {
            const index = Number(row.closest('[aria-rowindex]')?.getAttribute('aria-rowindex'));
            if (!release.rows.has(index)) work.news = now;
            release.rows.set(index, read(row));
        }
        const place = grid.getBoundingClientRect();
        if (release.rows.size < release.size && place.top < innerHeight && place.bottom > 0) waiting = true;
        work.releases.set(id, release);
    }
    if (!grid) return now - work.since > 12000 ? {complete: true, releases: []} : null;
    let view = grid.parentElement;
    while (view && !(view.scrollHeight > view.clientHeight + 4 && /(auto|scroll)/.test(getComputedStyle(view).overflowY))) view = view.parentElement;
    const end = !view || view.scrollTop + view.clientHeight >= view.scrollHeight - 4;
    if (end && now - work.news > (waiting ? 7000 : 1500) || work.releases.size >= 80 || now - work.since > 32000) {
        window.__monoArtist = null;
        return {complete: true, releases: [...work.releases.values()].map(({rows, ...release}) => ({...release,
            tracks: [...rows].sort((a, b) => a[0] - b[0]).map(([, track]) => ({...track, art: track.art || release.art})).filter(track => track.id && track.title)}))};
    }
    if (!end && now - work.moved > (waiting ? 2500 : 200)) {
        work.moved = now;
        view.scrollTop += view.clientHeight * 0.7;
    }
    return null;
}
