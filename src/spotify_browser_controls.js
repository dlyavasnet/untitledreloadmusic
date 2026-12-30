(action, value) => {
    if (location.hostname !== 'open.spotify.com') return false;
    const q = (selector) => document.querySelector(selector);
    const play = q('[data-testid="control-button-playpause"]');
    const bar = q('[data-testid="now-playing-bar"]');
    const playingAd = bar?.getAttribute('data-testadtype');
    const ad = !!playingAd && playingAd !== 'ad-type-none' ||
        !!bar?.querySelector('[data-testid="context-item-info-ad-subtitle"], [data-testid="ad-link"], [data-testid="ad-type-indicator"]');
    const usable = (node) => node && !node.disabled && node.getAttribute('aria-disabled') !== 'true';
    const click = (node) => {
        if (!usable(node)) return false;
        node.click();
        return true;
    };
    const range = (node, fraction) => {
        if (!usable(node)) return false;
        const min = Number(node.min) || 0;
        const max = Number(node.max) || 100;
        Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(node, min + Math.max(0, Math.min(1, fraction)) * (max - min));
        for (const type of ['input', 'change', 'pointerup', 'mouseup']) node.dispatchEvent(new Event(type, {bubbles: true}));
        return true;
    };
    const isPlaying = button => {
        const label = button?.getAttribute('aria-label') || '';
        if (/pause|пауз|приостанов|припинити/i.test(label)) return true;
        if (/play|слушать|воспроизвести|відтворити|слухати/i.test(label)) return false;
        return navigator.mediaSession?.playbackState === 'playing';
    };
    if (action === 'pause') {
        const paused = !isPlaying(play);
        return paused === value || click(play);
    }
    if (action === 'volume') return range(q('[data-testid="volume-bar"] input[type="range"]'), value);
    if (action === 'search') {
        if (!/^\/(search|collection|artist|playlist|album)\//.test(value)) return false;
        window.__monoRows = null;
        window.__monoResultsSince = performance.now();
        if (location.pathname === value) return true;
        // The old results stay on the page for a while after the address has changed.
        window.__monoOldResults = Array.from(document.querySelectorAll('main a[href*="/track/"], main a[href*="/artist/"], main a[href*="/album/"]'), a => a.pathname).join();
        history.pushState({}, '', value);
        dispatchEvent(new PopStateEvent('popstate', {state: {}}));
        return true;
    }
    if (ad) return false;
    if (action === 'open') {
        if (!/^[a-zA-Z0-9]+$/.test(value)) return false;
        const path = '/track/' + value;
        if (location.pathname !== path) {
            window.__monoPrevious = {
                button: q('[data-testid="action-bar-row"] [data-testid="play-button"]'),
                title: q('[data-testid="entityTitle"]')?.textContent?.trim(),
                at: performance.now()
            };
            history.pushState({}, '', path);
            dispatchEvent(new PopStateEvent('popstate', {state: {}}));
        }
        return true;
    }
    if (action === 'play_page') {
        const button = q('[data-testid="action-bar-row"] [data-testid="play-button"]');
        const title = q('[data-testid="entityTitle"]')?.textContent?.trim();
        const id = location.pathname.split('/').pop();
        if (!usable(button) || !title) return false;
        // The address changes before the page does: do not press the old button.
        const previous = window.__monoPrevious;
        if (previous && previous.button === button && previous.title === title && performance.now() - previous.at < 1500) return false;
        const name = bar?.querySelector('[data-testid="context-item-link"], [data-testid="context-item-info-title"]')?.textContent?.trim() || '';
        const artist = bar?.querySelector('[data-testid="now-playing-widget-v2-byline"], [data-testid="context-item-info-subtitles"]')?.textContent?.trim() || '';
        window.__monoPrevious = null;
        window.__monoAsked = {id, title, before: name && name + '\n' + artist};
        if (!isPlaying(button)) return click(button);
        const plain = text => (text || '').toLowerCase().split(/ - | \(/)[0].trim();
        if (plain(name) === plain(title)) return true;
        // After the end of a track Spotify plays similar ones as if they belonged to
        // its page. The track itself is then one step back.
        const back = q('[data-testid="control-button-skip-back"]');
        const position = Number(q('[data-testid="playback-duration"]')?.dataset.testPosition) || 0;
        if (position > 2900) click(back);
        return click(back);
    }
    if (action === 'seek') {
        const slider = q('[data-testid="playback-progressbar"] input[type="range"]');
        const max = Number(slider?.max);
        if (!usable(slider) || !(max > 1000)) return false;
        // By default the slider moves in steps of five seconds.
        const step = slider.step;
        slider.step = 1;
        const done = range(slider, Number(value) / max);
        slider.step = step;
        return done;
    }
    return false;
}
