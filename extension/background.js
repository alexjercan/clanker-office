// The background script owns the office of each tab and every connection to the Office.
// Content scripts supply only the user's draft and the target they selected.
// Chromium runs this as a service worker. Firefox loads protocol.js from the manifest instead.
if (typeof importScripts === 'function') importScripts('protocol.js');
const {HOST, NATIVE, STATUS, MESSAGE, SEND_PORT, VOICE_PORT, CONTENT_SCRIPTS, PIN_PREFIX, DRAFT_PREFIX, SCREENSHOTS,
    DRAFT_SCREENSHOTS, ERROR} = ClankerOfficeDesignProtocol;
// Toolbar badge of a tab. The browser clears it when the tab opens another page.
const BADGE = Object.freeze({
    off: {text: '', color: '#606060'},
    on: {text: 'ON', color: '#ffdd33'},
    paused: {text: '||', color: '#606060'},
});
const CAPTURE_TYPE = 'image/png';
// Stitched screenshots shrink to fit all three limits. A tall element stays readable along its short edge.
const CAPTURE_SHORT_EDGE_LIMIT = 2000;
const CAPTURE_LONG_EDGE_LIMIT = 8000;
const CAPTURE_PIXEL_LIMIT = 8_000_000;
// Matches IMAGE_MAX in crates/office-mcp/src/browser/comment.rs. The Office rejects a larger data URL.
const CAPTURE_URL_LIMIT = 8 * 1024 * 1024;
// Chromium allows a fixed number of visible tab captures per second. The margin absorbs timer jitter.
const CAPTURE_WINDOW_MS = 1050;

// Limits of the Office for a draft, see crates/office-mcp/src/browser. It refuses the whole draft for one wrong
// element, so check each element when it comes.
const DRAFT_ELEMENTS = 50;
const URL_BYTES = 4096;
const SELECTOR_BYTES = 1024;

const pinKey = tabId => PIN_PREFIX + tabId;

async function readPin(tabId) {
    const key = pinKey(tabId);
    return (await chrome.storage.session.get(key))[key] ?? null;
}

// Why a native port closed. A missing host and a host that exits before it answers both mean that the Office is
// unreachable. Firefox reports the reason on the port. Chromium reports it in lastError.
function closeReason(closed) {
    const reason = closed.error?.message ?? chrome.runtime.lastError?.message ?? '';
    return /not found|forbidden|no such native application/i.test(reason) ? ERROR.unavailable : ERROR.lost;
}

// Start one native host for one exchange. finish returns the result, or undefined for a frame of another kind.
function exchange(messages, finish) {
    return new Promise((resolve, reject) => {
        let settled = false;
        let port;
        const settle = (action, value) => {
            if (settled) return;
            settled = true;
            port.disconnect();
            action(value);
        };
        try {
            port = chrome.runtime.connectNative(HOST);
        } catch {
            reject(new Error(ERROR.unavailable));
            return;
        }
        port.onMessage.addListener(frame => {
            if (frame?.type === NATIVE.error) return settle(reject, new Error(String(frame.error)));
            const result = finish(frame);
            if (result !== undefined) settle(resolve, result);
        });
        port.onDisconnect.addListener(closed => {
            if (settled) return;
            settled = true;
            reject(new Error(closeReason(closed)));
        });
        for (const message of messages) port.postMessage(message);
    });
}

function listFloors() {
    return exchange([{type: NATIVE.floors}], frame => frame?.type === NATIVE.floors ? frame.floors : undefined);
}

async function setBadge(tabId, {text, color}) {
    await chrome.action.setBadgeBackgroundColor({tabId, color});
    await chrome.action.setBadgeText({tabId, text});
}

// The pin of a tab is {floor, paused, builder, place}. place is where the user moved the palette, or null.
async function savePin(tabId, change) {
    const pinned = await readPin(tabId);
    if (!pinned) throw new Error(ERROR.unpinned);
    await chrome.storage.session.set({[pinKey(tabId)]: {...pinned, ...change}});
}

// Show the palette in the page of the tab. The content script ignores a second load.
async function show(tabId) {
    const {floor, paused, builder, place} = await readPin(tabId);
    await chrome.scripting.executeScript({target: {tabId}, files: CONTENT_SCRIPTS});
    await chrome.tabs.sendMessage(tabId, {type: MESSAGE.activate, office: floor.name, paused, builder, place});
    await setBadge(tabId, paused ? BADGE.paused : BADGE.on);
}

async function pin(tabId, floor) {
    const {builder = false, place = null} = await readPin(tabId) ?? {};
    await chrome.storage.session.set({[pinKey(tabId)]: {floor, paused: false, builder, place}});
    await show(tabId);
}

async function pause(tabId) {
    await savePin(tabId, {paused: true});
    await chrome.tabs.sendMessage(tabId, {type: MESSAGE.pause});
    await setBadge(tabId, BADGE.paused);
}

async function resume(tabId) {
    await savePin(tabId, {paused: false});
    // The page can be new since the pause.
    await show(tabId);
}

// Use the Prompt Builder in the tab, or send each comment at once.
async function setMode(tabId, builder) {
    await savePin(tabId, {builder});
    // A page without the palette gets the mode with Resume.
    await chrome.tabs.sendMessage(tabId, {type: MESSAGE.mode, builder}).catch(() => {});
}

// The pin for the popup. A tab without a badge has a page without the palette, so Resume must start the review there.
async function pinned(tabId) {
    const pin = await readPin(tabId);
    if (!pin) return null;
    return {...pin, paused: pin.paused || await chrome.action.getBadgeText({tabId}) !== BADGE.on.text};
}

async function unpin(tabId) {
    await chrome.storage.session.remove(pinKey(tabId));
    await setBadge(tabId, BADGE.off);
    await chrome.tabs.sendMessage(tabId, {type: MESSAGE.deactivate}).catch(() => {});
    // Do not wait for a draft that is on its way to the Office. The next pin reads its draft after this.
    inOrder(draftKey(tabId), () => clearDraft(tabId)).catch(() => {});
}

// The draft of a tab is {prompt, nonce, elements}. It is in the session storage, so it stays when the page changes or
// the browser stops this script. The storage is too small for screenshots. They are in a database, by element ID.
const draftKey = tabId => DRAFT_PREFIX + tabId;

async function readDraft(tabId) {
    const key = draftKey(tabId);
    return (await chrome.storage.session.get(key))[key] ?? {prompt: '', nonce: null, elements: []};
}

// The Office makes one ticket for each nonce. A retry of the same draft keeps it. A changed draft must get a new one,
// or a lost answer would hide the change.
async function saveDraft(tabId, draft, nonce = null) {
    await chrome.storage.session.set({[draftKey(tabId)]: {...draft, nonce}});
}

// Changes with the same key run one at a time: those of a draft, also with its sending, and those of a pin.
const queues = new Map();
function inOrder(key, change) {
    const run = (queues.get(key) ?? Promise.resolve()).then(change);
    const settled = run.catch(() => {}).then(() => {
        if (queues.get(key) === settled) queues.delete(key);
    });
    queues.set(key, settled);
    return run;
}

// Run one request on the screenshots. The result is there after the data is on the disk.
async function screenshots(mode, request) {
    const db = await new Promise((resolve, reject) => {
        const open = indexedDB.open(SCREENSHOTS, 1);
        open.onupgradeneeded = () => open.result.createObjectStore(SCREENSHOTS);
        open.onsuccess = () => resolve(open.result);
        open.onerror = () => reject(open.error);
    });
    try {
        return await new Promise((resolve, reject) => {
            const transaction = db.transaction(SCREENSHOTS, mode);
            const done = request(transaction.objectStore(SCREENSHOTS));
            transaction.oncomplete = () => resolve(done.result);
            transaction.onabort = () => reject(transaction.error);
        });
    } finally {
        db.close();
    }
}

const deleteScreenshot = id => screenshots('readwrite', store => store.delete(id));
const bytes = text => new TextEncoder().encode(text).length;

// What the page shows of its draft.
async function showDraft(tabId) {
    const {prompt, elements} = await readDraft(tabId);
    return {prompt, elements: elements.map(({id, target}) => ({id, selector: target.selector, text: target.text}))};
}

async function setPrompt(tabId, prompt) {
    const draft = await readDraft(tabId);
    if (draft.prompt !== prompt) await saveDraft(tabId, {...draft, prompt});
}

// The result tells the page if the draft had no place for the screenshot.
async function addElement(tabId, url, {id, title, target, image}) {
    const draft = await readDraft(tabId);
    if (draft.elements.length >= DRAFT_ELEMENTS) throw new Error(ERROR.draftFull);
    if (bytes(url) > URL_BYTES || bytes(target.selector) > SELECTOR_BYTES) throw new Error(ERROR.draftAddress);
    const screenshot = Boolean(image) && draft.elements.filter(element => element.screenshot).length < DRAFT_SCREENSHOTS;
    if (screenshot) await screenshots('readwrite', store => store.put(image.slice(image.indexOf(',') + 1), id));
    try {
        await saveDraft(tabId, {...draft, elements: [...draft.elements, {id, url, title, target, screenshot}]});
    } catch (error) {
        if (screenshot) await deleteScreenshot(id);
        throw error;
    }
    return {dropped: Boolean(image) && !screenshot};
}

async function removeElement(tabId, id) {
    const draft = await readDraft(tabId);
    const element = draft.elements.find(element => element.id === id);
    if (!element) return;
    await saveDraft(tabId, {...draft, elements: draft.elements.filter(other => other !== element)});
    if (element.screenshot) await deleteScreenshot(id);
}

async function clearDraft(tabId) {
    const {elements} = await readDraft(tabId);
    await chrome.storage.session.remove(draftKey(tabId));
    for (const {id, screenshot} of elements) if (screenshot) await deleteScreenshot(id);
}

// Send the draft as one ticket: its text, and then each screenshot. The draft stays until the Office has the ticket.
async function sendDraft(tabId, url, pageTitle) {
    const pinned = await readPin(tabId);
    if (!pinned) throw new Error(ERROR.unpinned);
    const draft = await readDraft(tabId);
    const prompt = draft.prompt.trim();
    if (/[^\P{Cc}\n\t]/u.test(prompt)) throw new Error(ERROR.draftText);
    const nonce = draft.nonce ?? crypto.randomUUID();
    await saveDraft(tabId, draft, nonce);
    const files = [], items = [];
    for (const [index, {id, url, title, target, screenshot}] of draft.elements.entries()) {
        const item = {url, target};
        if (title) item.title = title;
        if (screenshot) {
            const data = await screenshots('readonly', store => store.get(id));
            if (!data) throw new Error(ERROR.draftScreenshot);
            // The Office numbers the elements in the same way.
            item.screenshot = `screenshot-${index + 1}.png`;
            files.push({type: NATIVE.file, nonce, name: item.screenshot, data});
        }
        items.push(item);
    }
    const batch = {type: NATIVE.batch, nonce, floor: pinned.floor.id, path: pinned.floor.path, prompt, url, items, files: files.map(file => file.name)};
    if (pageTitle) batch.page_title = pageTitle;
    const {status, error, ticket, office} = await exchange([batch, ...files], statusOf(nonce));
    if (status !== STATUS.created) throw new Error(error);
    await clearDraft(tabId);
    return {ticket, office};
}

const statusOf = nonce => frame => frame?.type === NATIVE.status && frame.nonce === nonce ? frame : undefined;

function bytesToBase64(bytes) {
    let text = '';
    for (let i = 0; i < bytes.length; i += 0x8000) text += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
    return btoa(text);
}

const sleep = ms => new Promise(resolve => setTimeout(resolve, ms));

// Captures run one at a time. Where the browser limits the rate, wait for a free slot instead of failing.
const captureTimes = [];
let captureQueue = Promise.resolve();
function captureVisible(windowId) {
    const run = captureQueue.then(async () => {
        const limit = chrome.tabs.MAX_CAPTURE_VISIBLE_TAB_CALLS_PER_SECOND;
        if (limit) {
            while (captureTimes.length && Date.now() - captureTimes[0] >= CAPTURE_WINDOW_MS) captureTimes.shift();
            if (captureTimes.length >= limit) await sleep(captureTimes.shift() + CAPTURE_WINDOW_MS - Date.now());
            captureTimes.push(Date.now());
        }
        return chrome.tabs.captureVisibleTab(windowId, {format: 'png'});
    });
    captureQueue = run.catch(() => {});
    return run;
}

// One screenshot in progress per tab, keyed by tab ID.
const stitches = new Map();

// size is the element area in CSS pixels. viewport is the window size that captureVisibleTab covers.
function captureStart(tabId, size, viewport) {
    stitches.set(tabId, {size, viewport, canvas: null, context: null, scale: 0, shrink: 0});
}

// Copy a CSS pixel rectangle of the visible tab to offset at (CSS pixels) in the element.
async function captureTile(tabId, windowId, rect, at) {
    const stitch = stitches.get(tabId);
    if (!stitch) throw new Error(ERROR.captureOrder);
    const shot = await captureVisible(windowId);
    const bitmap = await createImageBitmap(await (await fetch(shot)).blob());
    if (!stitch.canvas) {
        stitch.scale = bitmap.width / stitch.viewport.width;
        const width = stitch.size.width * stitch.scale, height = stitch.size.height * stitch.scale;
        stitch.shrink = Math.min(1, CAPTURE_SHORT_EDGE_LIMIT / Math.min(width, height),
            CAPTURE_LONG_EDGE_LIMIT / Math.max(width, height), Math.sqrt(CAPTURE_PIXEL_LIMIT / (width * height)));
        stitch.canvas = new OffscreenCanvas(Math.max(1, Math.round(width * stitch.shrink)),
            Math.max(1, Math.round(height * stitch.shrink)));
        // A GPU canvas in the service worker reads back as transparent with ANGLE on Vulkan. Keep it on the CPU.
        stitch.context = stitch.canvas.getContext('2d', {willReadFrequently: true});
    }
    const {scale, shrink} = stitch;
    const left = Math.max(0, Math.round(rect.x * scale));
    const top = Math.max(0, Math.round(rect.y * scale));
    const right = Math.min(bitmap.width, Math.round((rect.x + rect.width) * scale));
    const bottom = Math.min(bitmap.height, Math.round((rect.y + rect.height) * scale));
    if (right <= left || bottom <= top) return;
    const x = Math.round(at.x * scale * shrink), y = Math.round(at.y * scale * shrink);
    stitch.context.drawImage(bitmap, left, top, right - left, bottom - top, x, y,
        Math.round((at.x * scale + right - left) * shrink) - x, Math.round((at.y * scale + bottom - top) * shrink) - y);
}

async function captureFinish(tabId) {
    const stitch = stitches.get(tabId);
    stitches.delete(tabId);
    if (!stitch) throw new Error(ERROR.captureOrder);
    if (!stitch.canvas) return null;
    const {canvas, context} = stitch;
    if (transparent(context, canvas)) throw new Error(ERROR.capture);
    const blob = await canvas.convertToBlob({type: CAPTURE_TYPE});
    const image = `data:${CAPTURE_TYPE};base64,` + bytesToBase64(new Uint8Array(await blob.arrayBuffer()));
    if (image.length > CAPTURE_URL_LIMIT) throw new Error(ERROR.captureSize);
    return {image, width: canvas.width, height: canvas.height};
}

function transparent(context, canvas) {
    const pixels = context.getImageData(0, 0, canvas.width, canvas.height).data;
    for (let i = 3; i < pixels.length; i += 4) if (pixels[i]) return false;
    return true;
}

chrome.runtime.onMessage.addListener((message, sender, reply) => {
    const run = async () => {
        // The popup names a tab. A content script can only change its own one, so its message cannot name another.
        const popup = sender.url?.startsWith(chrome.runtime.getURL(''));
        if (!popup && !sender.tab) throw new Error('Unsupported request.');
        const tabId = popup ? message?.tabId : sender.tab.id;
        const change = run => inOrder(pinKey(tabId), run);
        switch (message?.type) {
        case MESSAGE.unpin: return change(() => unpin(tabId));
        case MESSAGE.pause: return change(() => pause(tabId));
        case MESSAGE.resume: return change(() => resume(tabId));
        case MESSAGE.mode: return change(() => setMode(tabId, Boolean(message.builder)));
        }
        if (popup) {
            switch (message?.type) {
            case MESSAGE.floors: return listFloors();
            case MESSAGE.pinned: return pinned(tabId);
            case MESSAGE.pin: return change(() => pin(tabId, message.floor));
            }
        } else {
            const tab = sender.tab, draft = run => inOrder(draftKey(tabId), run);
            switch (message?.type) {
            case MESSAGE.place: return change(() => savePin(tabId, {place: {x: Number(message.x), y: Number(message.y)}}));
            case MESSAGE.captureStart: return captureStart(tabId, message.size, message.viewport);
            case MESSAGE.captureTile: return captureTile(tabId, tab.windowId, message.rect, message.at);
            case MESSAGE.captureFinish: return captureFinish(tabId);
            case MESSAGE.draftRead: return draft(() => showDraft(tabId));
            case MESSAGE.draftPrompt: return draft(() => setPrompt(tabId, String(message.prompt)));
            case MESSAGE.draftAdd: return draft(() => addElement(tabId, sender.url, message.element));
            case MESSAGE.draftRemove: return draft(() => removeElement(tabId, message.id));
            case MESSAGE.draftClear: return draft(() => clearDraft(tabId));
            case MESSAGE.draftSend: return draft(() => sendDraft(tabId, sender.url, message.title));
            }
        }
        throw new Error('Unsupported request.');
    };
    run().then(value => reply({ok: true, value}), error => reply({ok: false, error: error.message}));
    return true;
});

// Record with the microphone of the Office while the port of the page is open. The page gets {text} for each part,
// and then {done: true} or {error}. Its only message is NATIVE.voiceStop: the rest of the text still comes.
async function relayVoice(page) {
    let native = null, open = true, stopped = false;
    const finish = result => {
        if (!open) return;
        open = false;
        native?.disconnect();
        page.postMessage(result);
        page.disconnect();
    };
    page.onDisconnect.addListener(() => {
        open = false;
        native?.disconnect();
    });
    page.onMessage.addListener(message => {
        if (message?.type !== NATIVE.voiceStop || !open || stopped) return;
        stopped = true;
        native?.postMessage({type: NATIVE.voiceStop});
    });
    const pinned = await readPin(page.sender.tab.id);
    if (!open) return;
    if (!pinned) return finish({error: ERROR.unpinned});
    try {
        native = chrome.runtime.connectNative(HOST);
    } catch {
        return finish({error: ERROR.unavailable});
    }
    native.onMessage.addListener(frame => {
        if (!open) return;
        if (frame?.error !== undefined) return finish({error: String(frame.error)});
        if (frame?.type !== NATIVE.voice) return;
        if (frame.text === undefined) return finish({done: true});
        page.postMessage({text: String(frame.text)});
    });
    native.onDisconnect.addListener(closed => finish({error: closeReason(closed)}));
    native.postMessage({type: NATIVE.voiceStart});
    if (stopped) native.postMessage({type: NATIVE.voiceStop});
}

chrome.runtime.onConnect.addListener(port => {
    if (port.name === VOICE_PORT && port.sender?.tab) return void relayVoice(port);
    if (port.name !== SEND_PORT || !port.sender?.tab) return port.disconnect();
    const tabId = port.sender.tab.id;
    const url = port.sender.url;
    port.onMessage.addListener(async draft => {
        const report = result => {
            try {
                port.postMessage(result);
            } catch {
                // The tab closed or navigated. The Office keeps the ticket.
            }
        };
        const pinned = await readPin(tabId);
        if (!pinned) return report({status: STATUS.failed, error: ERROR.unpinned});
        const message = {
            type: NATIVE.send,
            nonce: String(draft.nonce),
            floor: pinned.floor.id,
            path: pinned.floor.path,
            prompt: String(draft.prompt),
            url,
            title: String(draft.title ?? ''),
            target: draft.target,
        };
        if (!message.title) delete message.title;
        if (draft.image) message.image = String(draft.image);
        try {
            const {status, error, ticket, office} = await exchange([message], statusOf(message.nonce));
            report({status, error, ticket, office});
        } catch (error) {
            report({status: STATUS.failed, error: error.message});
        }
    });
});

// The palette comes back on a new page of the tab. A page without a badge is new. The browser refuses this after a change
// to another site, because the user did not click the button there. The popup then shows Resume.
// With the Back button, the browser can show an old page with its palette. After a Stop, this palette must go.
chrome.tabs.onUpdated.addListener((tabId, {status}) => {
    if (status !== 'complete') return;
    inOrder(pinKey(tabId), async () => {
        if (!await readPin(tabId)) await chrome.tabs.sendMessage(tabId, {type: MESSAGE.deactivate});
        else if (!await chrome.action.getBadgeText({tabId})) await show(tabId);
    }).catch(() => {});
});

chrome.tabs.onRemoved.addListener(tabId => {
    stitches.delete(tabId);
    chrome.storage.session.remove(pinKey(tabId));
    inOrder(draftKey(tabId), () => clearDraft(tabId)).catch(() => {});
});

// The session storage is empty after a start of the browser or an update of the extension. The database is not.
const clearScreenshots = () => screenshots('readwrite', store => store.clear());
chrome.runtime.onStartup.addListener(clearScreenshots);
chrome.runtime.onInstalled.addListener(clearScreenshots);
