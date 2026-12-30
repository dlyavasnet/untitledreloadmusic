(() => {
    const q = (selector) => document.querySelector(selector);
    const bar = q('[data-testid="now-playing-bar"]');
    const play = bar?.querySelector('[data-testid="control-button-playpause"]');
    const meta = navigator.mediaSession?.metadata;
    const name = bar?.querySelector('[data-testid="context-item-link"], [data-testid="context-item-info-title"]')?.textContent?.trim() || meta?.title || '';
    const artist = bar?.querySelector('[data-testid="now-playing-widget-v2-byline"], [data-testid="context-item-info-subtitles"]')?.textContent?.trim() || meta?.artist || '';
    const label = play?.getAttribute('aria-label') || '';
    const playing = /pause|пауз|приостанов|припинити/i.test(label) ||
        (!/play|слушать|воспроизвести|відтворити|слухати/i.test(label) && navigator.mediaSession?.playbackState === 'playing');
    const playingAd = bar?.getAttribute('data-testadtype');
    const ad = !!playingAd && playingAd !== 'ad-type-none' ||
        !!bar?.querySelector('[data-testid="context-item-info-ad-subtitle"], [data-testid="ad-link"], [data-testid="ad-type-indicator"]');

    // The bar names a track but not its id, and may name it differently from the
    // track's page («… - 2022 Remaster»). So a track is known by being the one
    // that came up after our click; see `play_page`.
    const key = name && name + '\n' + artist;
    const plain = text => (text || '').toLowerCase().split(/ - | \(|\n/)[0].trim();
    const asked = window.__monoAsked;
    if (asked && key && playing && !ad && (key !== asked.before || plain(name) === plain(asked.title))) {
        window.__monoPlaying = {key, id: asked.id};
        window.__monoAsked = null;
    }
    const known = window.__monoPlaying;
    const id = known && known.key === key && !window.__monoAsked ? known.id : null;

    const clock = (text) => {
        const parts = (text || '').trim().split(':').map(Number);
        return parts.every(Number.isFinite) ? parts.reduce((a, b) => a * 60 + b, 0) * 1000 : 0;
    };
    const length = q('[data-testid="playback-duration"]');
    const shown = clock(q('[data-testid="playback-position"]')?.textContent);
    const exact = Number(length?.dataset.testPosition ?? NaN);
    const raw = Number.isFinite(exact) ? exact : shown;
    const text = length?.textContent?.trim() || '';
    const rounded = text.startsWith('-') ? shown + clock(text.slice(1)) : clock(text);
    const max = Number(q('[data-testid="playback-progressbar"] input[type="range"]')?.max);
    const duration = Math.abs(max - rounded) < 1500 ? Math.round(max) : rounded;
    // The page counts once a second; in between the time is ours.
    const now = performance.now();
    let tick = window.__monoTick;
    if (!tick || tick.raw !== raw || tick.key !== key || !playing) tick = window.__monoTick = {raw, key, at: now};
    const still = playing ? now - tick.at : 0;
    const position = Math.round(raw > 0 ? Math.min(raw + Math.min(still, 1000), duration || Infinity) : 0);

    const large = src => src?.replace('/ab67616d00004851', '/ab67616d0000b273').replace('/ab67616d000011eb', '/ab67616d0000b273').replace('/ab67616d00001e02', '/ab67616d0000b273');
    const art = large(bar?.querySelector('[data-testid="cover-art-image"], img')?.src) || null;
    return {
        signed_in: location.hostname === 'open.spotify.com' && !!q('[data-testid="user-widget-link"], [data-testid="user-widget-name"], [data-testid="user-widget"]') && !q('[data-testid="login-button"]'),
        guest: location.hostname === 'open.spotify.com' && !!q('[data-testid="login-button"]'),
        ready: !!play, page: location.pathname,
        playing, id, ad,
        // The bar also shows what the account plays on a phone or another computer.
        local: !window.__monoMedia || [...window.__monoMedia].some(item => !item.paused && (!item.muted || item.__monoAd)), title: name, artist, art, position, duration,
        // Spotify went on to something nobody asked for.
        moved: !!known && !window.__monoAsked && !ad && !!key && known.key !== key,
        still: Math.round(still)
    };
})()
