const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const test = require("node:test");
const vm = require("node:vm");

const html = fs.readFileSync(path.join(__dirname, "../src/spotify_player.html"), "utf8");
const script = html.match(/<script>([\s\S]*?)<\/script>/)[1];
const uri = "spotify:track:example";
const turn = () => new Promise(resolve => setImmediate(resolve));

function session(fetch, waitForConnection = () => {}) {
    const clients = [];
    const events = [];
    const timers = new Map();
    const calls = [];
    let now = 0;
    let poll;
    const window = {
        addEventListener() {},
        ipc: {
            postMessage(raw) {
                const event = JSON.parse(raw);
                events.push(event);
                if (event.type === "token_needed") {
                    queueMicrotask(() => window.receive({ type: "token", token: "test-token", request_id: event.request_id }));
                }
            }
        }
    };
    class Player {
        constructor({ volume }) {
            this.id = "device-" + (clients.length + 1);
            this.listeners = {};
            this.volume = volume;
            clients.push(this);
        }
        addListener(type, receive) { this.listeners[type] = receive; }
        async connect() {
            await waitForConnection(this.id);
            this.listeners.ready({ device_id: this.id });
            return true;
        }
        disconnect() { this.disconnected = true; }
        async pause() {}
        async setVolume(value) { this.volume = value; }
        async getCurrentState() { return this.state; }
    }
    window.Spotify = { Player };
    const context = vm.createContext({
        window,
        document: { title: "Test" },
        Spotify: { Player },
        URL, AbortController, AbortSignal, Date: { now: () => now },
        fetch: (url, options) => {
            const request = { device: url.searchParams.get("device_id"), options };
            calls.push(request);
            return fetch(request);
        },
        setTimeout(callback, ms) {
            const id = Symbol();
            timers.set(id, { callback, ms });
            return id;
        },
        clearTimeout(id) { timers.delete(id); },
        setInterval(callback, ms) { if (ms === 250) poll = callback; }
    });
    vm.runInContext(script, context);

    return {
        events, clients, calls,
        send(command) { window.receive(command); },
        async warm() {
            window.receive({ type: "warm", generation: 0, volume: 0 });
            await turn();
        },
        retry() {
            const [id, timer] = [...timers].find(([, timer]) => timer.ms === 1000);
            timers.delete(id);
            timer.callback();
        },
        queued() { return vm.runInContext("queue", context); },
        async meter(ms = 1000) {
            now += ms;
            await poll();
            return events.findLast(event => event.type === "meter")?.revision;
        },
        loudness(revision, sourceLufs, sourcePeak) {
            const { volume } = clients.at(-1);
            window.measureSpotify(revision, 10 ** ((sourceLufs + 0.691) / 10) * volume ** 2,
                sourcePeak * volume);
            return this.queued();
        }
    };
}

function load(generation, track = uri) {
    return { type: "load", generation, uri: track, position_ms: 0, paused: false, volume: 0 };
}

test("Spotify reconnects in the background when its idle device goes offline", async () => {
    const app = session(async () => ({ ok: true }));
    await app.warm();
    app.clients[0].listeners.not_ready();
    app.retry();
    await turn();
    assert.equal(app.clients.length, 2);
    assert.equal(app.calls.length, 0);
    app.send(load(1));
    await app.queued();
    assert.equal(app.calls[0].device, "device-2");
});

test("idle Spotify silently renews its device before a click after ten minutes", async () => {
    const app = session(async () => ({ ok: true }));
    await app.warm();
    for (let i = 0; i < 21; i++) {
        await app.meter(30000);
        await turn();
    }
    assert.equal(app.clients.length, 3);
    assert.equal(app.calls.length, 0);
    assert.ok(app.clients.slice(0, -1).every(client => client.disconnected));
    app.send(load(1));
    await app.queued();
    assert.deepEqual(app.calls.map(call => call.device), ["device-3"]);
});

test("idle renewal preserves a paused track and honors its new seek position", async () => {
    const app = session(async () => ({ ok: true }));
    await app.warm();
    app.send(load(1));
    await app.queued();
    const client = app.clients[0];
    client.state = { track_window: { current_track: { uri } }, duration: 180000, position: 1000, paused: false };
    await app.meter();
    await app.queued();
    for (let i = 0; i < 10; i++) await app.meter(30000);
    assert.equal(app.clients.length, 1, "an active track must keep its device");
    client.state = { ...client.state, position: 25000, paused: true };
    for (let i = 0; i < 9; i++) {
        await app.meter(30000);
        await turn();
    }
    assert.equal(app.clients.length, 2);
    assert.equal(app.calls.length, 1, "renewing a paused device must not start a track");
    app.send({ type: "seek", generation: 1, position_ms: 42000 });
    app.send({ type: "pause", generation: 1, paused: false });
    await app.queued();
    assert.equal(app.calls[1].device, "device-2");
    assert.equal(JSON.parse(app.calls[1].options.body).position_ms, 42000);
});

test("the first idle check after system suspend renews the device", async () => {
    const app = session(async () => ({ ok: true }));
    await app.warm();
    await app.meter(60000);
    await turn();
    assert.equal(app.clients.length, 2);
    assert.equal(app.calls.length, 0);
});

test("switching away during idle renewal cannot start the old Spotify selection", async () => {
    let finishConnection;
    const connecting = new Promise(resolve => { finishConnection = resolve; });
    const app = session(async () => ({ ok: true }), id => id === "device-2" ? connecting : undefined);
    await app.warm();
    await app.meter(60000);
    assert.equal(app.clients.length, 2);
    app.send(load(1));
    await turn();
    app.send({ type: "stop", generation: 2 });
    await app.queued();
    finishConnection();
    await turn();
    assert.equal(app.calls.length, 0);
});

test("a stale device gets replaced and only the current track is retried", async () => {
    let count = 0;
    const app = session(async () => ++count === 1 ? { status: 404 } : { ok: true });
    await app.warm();
    app.send(load(1));
    await app.queued();
    assert.deepEqual(app.calls.map(call => call.device), ["device-1", "device-2"]);
    assert.ok(app.clients[0].disconnected);
});

test("a rejected access token is refreshed without replacing the device", async () => {
    let count = 0;
    const app = session(async () => ++count === 1 ? { status: 401 } : { ok: true });
    await app.warm();
    app.send(load(1));
    await app.queued();
    assert.deepEqual(app.calls.map(call => call.device), ["device-1", "device-1"]);
    assert.deepEqual(app.events.filter(event => event.type === "token_needed").map(event => event.refresh),
        [false, true]);
});

test("switching sources retires an output with a pending play request", async () => {
    let completeRequest;
    const app = session(() => new Promise(resolve => { completeRequest = resolve; }));
    await app.warm();
    app.send(load(1));
    await turn();
    app.send({ type: "stop", generation: 2 });
    assert.ok(app.calls[0].options.signal.aborted);
    assert.ok(app.clients[0].disconnected);
    completeRequest({ ok: true });
    await app.queued();
    app.retry();
    await turn();
    assert.equal(app.clients.length, 2);
    assert.equal(app.calls.length, 1);
    assert.ok(!app.events.some(event => event.type === "state"));
});

test("another Spotify selection cancels the previous request immediately", async () => {
    let finishOld;
    let count = 0;
    const app = session(() => ++count === 1
        ? new Promise(resolve => { finishOld = resolve; }) : Promise.resolve({ ok: true }));
    await app.warm();
    app.send(load(1));
    await turn();
    app.send({ type: "select", generation: 2 });
    app.send(load(2, "spotify:track:replacement"));
    assert.ok(app.calls[0].options.signal.aborted);
    finishOld({ ok: true });
    await app.queued();
    assert.deepEqual(app.calls.map(call => call.device), ["device-1", "device-2"]);
    assert.deepEqual(JSON.parse(app.calls[1].options.body).uris, ["spotify:track:replacement"]);
});

test("the helper asks to be replaced when a selected device goes offline", async () => {
    const app = session(async () => ({ ok: true }));
    await app.warm();
    app.send(load(1));
    await app.queued();
    app.clients[0].listeners.not_ready();
    assert.ok(app.clients[0].disconnected);
    assert.deepEqual(app.events.find(event => event.type === "disconnected"),
        { type: "disconnected", generation: 1, refresh: false });
    app.send({ type: "stop", generation: 2 });
    app.retry();
    await app.queued();
    await turn();
    assert.equal(app.calls.length, 1);
});

test("a successful Web API response without audio triggers recovery", async () => {
    const app = session(async () => ({ ok: true }));
    await app.warm();
    app.send(load(1));
    await app.queued();
    for (let i = 0; i < 10; i++) await app.meter();
    assert.ok(app.events.some(event => event.type === "disconnected" && event.generation === 1));
    assert.ok(!app.events.some(event => event.type === "failed"));
});

test("SDK WebKit errors are reported as a stopped web view", async () => {
    const app = session(async () => ({ ok: true }));
    await app.warm();
    app.clients[0].listeners.playback_error({ message: "WebKit encountered an internal error" });
    assert.ok(app.events.some(event => event.type === "web_view_stopped"));
    assert.ok(!app.events.some(event => event.type === "failed"));
});

test("Spotify normalization converges for loud and quiet tracks at one slider setting", async () => {
    const app = session(async () => ({ ok: true }));
    await app.warm();
    const client = app.clients[0];
    for (const [generation, loudness, peak] of [[1, -8, 0.95], [2, -22, 0.3]]) {
        const track = `${uri}-${generation}`;
        app.send({ ...load(generation, track), volume: 0.5 });
        await app.queued();
        if (generation === 2) assert.ok(client.volume < 0.125);
        client.state = { track_window: { current_track: { uri: track } }, duration: 100000,
            position: 1000, paused: false };
        await app.meter();
        await app.queued();
        assert.equal(client.volume, 0.125);
        for (let i = 0; i < 12; i++) await app.loudness(await app.meter(), loudness, peak);
        const normalized = loudness + 20 * Math.log10(client.volume / 0.125);
        assert.ok(Math.abs(normalized + 16) < 0.75, `measured ${normalized} LUFS`);
    }

    const oldRevision = await app.meter();
    app.send({ type: "volume", generation: 2, volume: 0 });
    await app.queued();
    await app.loudness(oldRevision, -8, 0.95);
    assert.equal(client.volume, 0);
    app.send({ type: "stop", generation: 3 });
    await app.queued();
    await app.loudness(oldRevision, -8, 0.95);
    assert.equal(client.volume, 0);
});
