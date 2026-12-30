() => {
    // Runs in the player's page before its own scripts. An advertisement is made
    // silent and played sixteen times faster, so it is over in a second or two.
    if (location.hostname !== 'open.spotify.com' || window !== window.top) return;
    const media = new Set();
    const play = HTMLMediaElement.prototype.play;
    const restore = item => {
        if (!item.__monoAd) return;
        const {muted, rate} = item.__monoAd;
        item.__monoAd = null;
        item.playbackRate = rate;
        item.muted = muted;
    };
    HTMLMediaElement.prototype.play = function (...args) {
        if (!media.has(this)) {
            media.add(this);
            // The next track may come to the same element.
            for (const change of ['emptied', 'loadstart', 'ended']) this.addEventListener(change, () => restore(this));
        }
        return play.apply(this, args);
    };
    setInterval(() => {
        const type = document.querySelector('[data-testid="now-playing-bar"]')?.getAttribute('data-testadtype');
        const ad = !!type && type !== 'ad-type-none';
        for (const item of media) {
            if (!ad) { restore(item); continue; }
            if (item.paused) continue;
            item.__monoAd ||= {muted: item.muted, rate: item.playbackRate};
            item.muted = true;
            if (item.playbackRate !== 16) item.playbackRate = 16;
        }
        if (ad) window.__monoAdsSkipped = (window.__monoAdsSkipped || 0) + 1;
    }, 80);
    window.__monoMedia = media;
}
