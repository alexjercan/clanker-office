// Point-and-send review UI. It runs in the extension's isolated world, so page scripts cannot call it.
// The page can still change its own DOM, so every value read from the page is treated as evidence only.
(() => {
    if (globalThis.ClankerOfficeDesign) return;
    const {ELEMENT, ERROR, MESSAGE, NATIVE, STATUS, SEND_PORT, VOICE_PORT, DRAFT_SCREENSHOTS} = ClankerOfficeDesignProtocol;
    const LABEL_LIMIT = 300;
    // The Office has the same limits, see crates/office-mcp/src/browser/comment.rs.
    const TEXT_LIMIT = 4000;
    const HTML_LIMIT = 20000;
    const BOX_WIDTH = 480;
    const MARGIN = 8;
    const SENT_NOTICE_MS = 2000;
    // At most this many window scroll positions per screenshot. Tall elements lose their bottom rows first.
    const TILE_LIMIT = 12;
    const TRUNCATED_NOTE = `The screenshot shows only the first ${TILE_LIMIT} screens of the element.`;
    // The Office sends speech at a pause, or after 12 seconds, see Chunker in crates/office-harnesses/src/voice.rs. A text
    // has no time of its own, so its length tells when the user began to say it. The numbers are for fast speech and a
    // fast transcription: if it is not clear, the text comes after the click. A short phrase ends with a longer pause.
    const SPEECH = {characterMs: 55, transcriptionMs: 300, pauseMs: 400, shortMs: 1500, shortPauseMs: 1000};
    const MIC_ICON = `<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" aria-hidden="true">
                    <rect x="5.5" y="1.5" width="5" height="8" rx="2.5" fill="currentColor"/>
                    <path d="M3 7.5a5 5 0 0 0 10 0M8 12.5v2M5.5 14.5h5"/>
                </svg>
                <span aria-hidden="true">...</span>`;
    // The states of the microphone button. The names are its CSS classes too.
    const MIC = Object.freeze({
        idle: {name: 'idle', label: 'Start voice input'},
        recording: {name: 'recording', label: 'Stop voice input'},
        finishing: {name: 'finishing', label: 'Finishing voice input'},
    });
    const OVERLAY_POSITIONS = ['fixed', 'sticky'];
    const BLOCKED_EVENTS = ['pointerdown', 'mousedown', 'pointerup', 'mouseup', 'dblclick', 'auxclick', 'contextmenu'];
    const OWN_EVENTS = [...BLOCKED_EVENTS, 'click', 'pointermove', 'mousemove', 'touchstart', 'touchend'];

    const host = document.createElement(ELEMENT);
    const root = host.attachShadow({mode: 'closed'});
    root.innerHTML = `<style>
        :host { all: initial; }
        * { box-sizing: border-box; font: 13px/1.4 system-ui, sans-serif; }
        #outline { position: fixed; pointer-events: none; border: 2px solid #ffdd33; background: #ffdd3322;
                   z-index: 2147483646; display: none; }
        #toast { position: fixed; z-index: 2147483647; width: max-content; max-width: 360px; padding: 6px 12px;
                 border-left: 3px solid #ffdd33; border-radius: 4px; background: #181818; color: #e4e4e4;
                 box-shadow: 0 2px 8px #0008; pointer-events: none; display: none; }
        button { cursor: pointer; color: #e4e4e4; background: #282828; border: 1px solid #555; border-radius: 3px;
                 padding: 2px 8px; }
        #palette, #composer { position: fixed; z-index: 2147483647; width: ${BOX_WIDTH}px; max-width: calc(100vw - 16px);
                              border-radius: 6px; background: #181818; color: #e4e4e4; box-shadow: 0 4px 16px #000a; }
        #composer { padding: 10px; display: none; }
        #bar { display: flex; flex-wrap: wrap; gap: 8px; align-items: center; padding: 8px 10px; cursor: grab; touch-action: none;
               user-select: none; -webkit-user-select: none; }
        #bar.dragged { cursor: grabbing; }
        #bar > svg { flex: none; width: 8px; color: #808080; }
        #bar button { flex: none; }
        #office { flex: 1 1 60px; min-width: 0; color: #ffdd33; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
        #mode { flex: none; display: flex; }
        #controls { flex: none; display: flex; gap: 8px; margin-left: auto; }
        #mode button:first-child { border-radius: 3px 0 0 3px; border-right: 0; }
        #mode button:last-child { border-radius: 0 3px 3px 0; }
        #mode button[aria-pressed="true"] { background: #ffdd33; border-color: #ffdd33; color: #181818; }
        #builder { padding: 10px; border-top: 1px solid #333; display: none; }
        #target { color: #a0a0a0; margin-bottom: 6px; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
        #shot { display: flex; gap: 8px; align-items: flex-start; margin-bottom: 6px; }
        #shot[hidden] { display: none; }
        #shot img { max-width: 160px; max-height: 90px; border: 1px solid #444; background: #fff; }
        textarea { display: block; width: 100%; min-height: 64px; max-height: 60vh; resize: vertical; color: #e4e4e4; background: #282828;
                   border: 1px solid #555; border-radius: 3px; padding: 6px; }
        textarea:focus { outline: 1px solid #ffdd33; }
        #mic, #speak { flex: none; width: 30px; height: 30px; padding: 0; display: flex; align-items: center;
                       justify-content: center; }
        svg { width: 16px; height: 16px; }
        #mic span, #speak span { display: none; }
        button:focus-visible { outline: 1px solid #ffdd33; }
        button.recording { color: #ffffff; background: #f43841; border-color: #f43841; }
        button.finishing svg { display: none; }
        #mic.finishing span, #speak.finishing span { display: inline; }
        button:disabled { cursor: default; color: #a0a0a0; }
        .status { color: #a0a0a0; }
        .status.error { color: #f43841; }
        #text { height: 110px; }
        #elements { display: flex; flex-wrap: wrap; gap: 4px; max-height: 84px; overflow-y: auto; }
        #elements div { display: flex; align-items: center; gap: 6px; max-width: 100%; margin-bottom: 6px;
                        padding-left: 6px; border: 1px solid #555; border-radius: 3px; }
        #elements span { max-width: 130px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
        #elements button { padding: 0 6px; border: 0; background: none; }
        .actions { display: flex; gap: 8px; align-items: center; margin-top: 6px; }
        .status { flex: 1; min-width: 0; }
    </style>
    <div id="outline"></div>
    <div id="toast" role="status"></div>
    <div id="palette" role="dialog" aria-label="Review with Office">
        <div id="bar">
            <svg viewBox="0 0 8 16" fill="currentColor" aria-hidden="true">
                <circle cx="2" cy="3" r="1.2"/><circle cx="6" cy="3" r="1.2"/><circle cx="2" cy="8" r="1.2"/>
                <circle cx="6" cy="8" r="1.2"/><circle cx="2" cy="13" r="1.2"/><circle cx="6" cy="13" r="1.2"/>
            </svg>
            <span id="office"></span>
            <div id="mode" role="group" aria-label="Mode">
                <button id="single" type="button">Single</button><button id="build" type="button">Prompt Builder</button>
            </div>
            <div id="controls">
                <button id="toggle" type="button"></button><button id="stop" type="button">Stop</button>
            </div>
        </div>
        <div id="builder">
            <div id="elements"></div>
            <textarea id="text" placeholder="Prompt" aria-label="Prompt"></textarea>
            <div class="actions">
                <button id="speak" type="button">
                    ${MIC_ICON}
                </button>
                <div id="result" class="status"></div>
                <button id="clear" type="button">Clear</button>
                <button id="send" type="button">Send</button>
            </div>
        </div>
    </div>
    <div id="composer" role="dialog" aria-label="Send feedback to the Office">
        <div id="target"></div>
        <div id="shot"><img id="thumb" alt="Screenshot of the target"><button id="remove" type="button">Remove</button></div>
        <textarea id="prompt" placeholder="Feedback" aria-label="Feedback"></textarea>
        <div class="actions">
            <button id="mic" type="button">
                ${MIC_ICON}
            </button>
            <div id="status" class="status"></div>
            <button id="cancel" type="button">Cancel</button>
            <button id="submit" type="button">Send</button>
        </div>
    </div>`;
    const $ = id => root.getElementById(id);
    const outline = $('outline'), composer = $('composer'), toast = $('toast'), prompt = $('prompt'), mic = $('mic');
    const palette = $('palette'), bar = $('bar'), builder = $('builder');

    let active = false; // Pinned and not paused. Only then does the page lose its clicks.
    let officeName = '';
    let spot = null; // Where the user moved the palette: {x, y}. It can be outside of a window that is now smaller.
    let drag = null; // The pointer on the palette, from its corner: {x, y}.
    let hovered = null;
    let draft = null;
    let builds = false; // The tab uses the Prompt Builder.
    // The draft of the Prompt Builder. The background script has the same elements in the same order.
    let elements = []; // {id, label}. The marker of an element has its place in this list.
    let captures = Promise.resolve(); // Clicks are faster than screenshots, so they wait here.
    let newest = null; // The element that Esc removes.
    let busy = false; // The draft loads or is on its way to the Office. Nothing can change it.
    let voice = null; // The recording for a box: {box, port, stopping, sends, heard, spokenAt, stoppedAt}.

    // The two places for a text. Each has a field, a microphone button and a line for its state.
    const comment = {
        field: prompt, mic, status: $('status'), send,
        note: () => draft?.note ?? {text: '', error: false},
        changed() {},
    };
    const report = {
        field: $('text'), mic: $('speak'), status: $('result'), send: sendBuilder,
        note: () => ({text: '', error: false}),
        changed: savePrompt,
    };

    const isOurs = event => event.composedPath().includes(host);
    const collapse = text => text.replace(/\s+/g, ' ').trim();
    // Half of a character at the end is not valid JSON for the Office.
    const cut = (text, limit) => text.slice(0, limit).replace(/[\uD800-\uDBFF]$/, '');
    const clip = (text, limit) => text.length > limit ? cut(text, limit - 3) + '...' : text;

    function selectorFor(element) {
        const unique = node => node.id && document.querySelectorAll('#' + CSS.escape(node.id)).length === 1;
        const parts = [];
        for (let node = element; node && node.nodeType === Node.ELEMENT_NODE; node = node.parentElement) {
            if (unique(node)) {
                parts.unshift('#' + CSS.escape(node.id));
                break;
            }
            let part = node.localName;
            const siblings = node.parentElement ? [...node.parentElement.children].filter(n => n.localName === node.localName) : [];
            if (siblings.length > 1) part += `:nth-of-type(${siblings.indexOf(node) + 1})`;
            parts.unshift(part);
            if (node === document.documentElement) break;
        }
        return parts.join(' > ');
    }

    function labelFor(element) {
        for (const name of ['aria-label', 'alt', 'title', 'placeholder']) {
            const value = collapse(element.getAttribute(name) ?? '');
            if (value) return clip(value, LABEL_LIMIT);
        }
        return clip(collapse(element.innerText ?? element.textContent ?? ''), LABEL_LIMIT);
    }

    // What the Office gets about the element. The text is the selection or the text of the element.
    function targetFor(element, text) {
        const html = element.outerHTML;
        return {selector: selectorFor(element), text, html: cut(html, HTML_LIMIT), html_length: html.length};
    }

    // The nearest element around the selection that is not a part of a line.
    function blockOf(range) {
        let block = range.commonAncestorContainer;
        if (block.nodeType !== Node.ELEMENT_NODE) block = block.parentElement;
        while (block.parentElement && getComputedStyle(block).display.startsWith('inline')) block = block.parentElement;
        return block;
    }

    function place(element, rect) {
        element.style.left = rect.x + 'px';
        element.style.top = rect.y + 'px';
        element.style.width = rect.width + 'px';
        element.style.height = rect.height + 'px';
    }

    function placeComposer(rect) {
        const height = composer.offsetHeight;
        let top = rect.bottom + MARGIN;
        if (top + height > innerHeight - MARGIN) top = rect.top - height - MARGIN;
        top = Math.min(Math.max(MARGIN, top), Math.max(MARGIN, innerHeight - height - MARGIN));
        const left = Math.min(Math.max(MARGIN, rect.left), Math.max(MARGIN, innerWidth - composer.offsetWidth - MARGIN));
        composer.style.left = left + 'px';
        composer.style.top = top + 'px';
    }

    // Keep the palette in the window. Without a spot, it is at the bottom right.
    function placePalette() {
        const right = Math.max(0, innerWidth - palette.offsetWidth), bottom = Math.max(0, innerHeight - palette.offsetHeight);
        const {x, y} = spot ?? {x: right - 2 * MARGIN, y: bottom - 2 * MARGIN};
        palette.style.left = Math.min(Math.max(0, x), right) + 'px';
        palette.style.top = Math.min(Math.max(0, y), bottom) + 'px';
        placeNotice();
    }

    function placeNotice() {
        const {right, top, bottom} = palette.getBoundingClientRect();
        const above = top - toast.offsetHeight - MARGIN;
        toast.style.left = Math.max(MARGIN, right - toast.offsetWidth) + 'px';
        toast.style.top = (above < 0 ? bottom + MARGIN : above) + 'px';
    }

    // Show a short result next to the palette, after the composer has closed.
    function notice(text) {
        toast.textContent = text;
        toast.style.display = 'block';
        placeNotice();
        clearTimeout(notice.timer);
        notice.timer = setTimeout(() => {
            toast.style.display = 'none';
        }, SENT_NOTICE_MS);
    }

    function setStatus(box, text, error = false) {
        box.status.textContent = text;
        box.status.className = error ? 'status error' : 'status';
    }

    // A random ID in UUID form, as the Office expects. crypto.randomUUID needs a secure context,
    // and plain http pages are not one.
    function newNonce() {
        const hex = Array.from(crypto.getRandomValues(new Uint8Array(16)), byte => byte.toString(16).padStart(2, '0')).join('');
        return [hex.slice(0, 8), hex.slice(8, 12), hex.slice(12, 16), hex.slice(16, 20), hex.slice(20)].join('-');
    }

    function nextFrame() {
        return new Promise(resolve => requestAnimationFrame(() => resolve()));
    }

    async function ask(message) {
        const response = await chrome.runtime.sendMessage(message);
        if (!response) throw new Error(ERROR.lost);
        if (!response.ok) throw new Error(response.error);
        return response.value;
    }

    function fixedIn(element) {
        for (let node = element; node; node = node.parentElement)
            if (getComputedStyle(node).position === 'fixed') return true;
        return false;
    }

    // Hide fixed and sticky elements that are not the target or around it, so they do not repeat on each tile.
    function hideOverlays(element) {
        const keep = new Set([host]);
        for (let node = element; node; node = node.parentElement) keep.add(node);
        const hidden = [];
        for (const node of document.querySelectorAll('*')) {
            if (keep.has(node) || !OVERLAY_POSITIONS.includes(getComputedStyle(node).position)) continue;
            hidden.push([node, node.style.getPropertyValue('visibility'), node.style.getPropertyPriority('visibility')]);
            node.style.setProperty('visibility', 'hidden', 'important');
        }
        return hidden;
    }

    function restoreOverlays(hidden) {
        for (const [node, value, priority] of hidden) {
            if (value) node.style.setProperty('visibility', value, priority);
            else node.style.removeProperty('visibility');
        }
    }

    // Plan the window scroll positions that show the element. Each tile is in document CSS pixels.
    // A fixed element, or one that fits in the window, is one tile of its visible part at the current scroll.
    function planTiles(element) {
        const rect = element.getBoundingClientRect();
        const view = {width: document.documentElement.clientWidth, height: document.documentElement.clientHeight};
        const fits = rect.left >= 0 && rect.top >= 0 && rect.right <= view.width && rect.bottom <= view.height;
        if (fits || fixedIn(element)) {
            const left = Math.max(0, rect.left), top = Math.max(0, rect.top);
            const width = Math.min(view.width, rect.right) - left, height = Math.min(view.height, rect.bottom) - top;
            return {size: {width, height}, tiles: [{x: left + scrollX, y: top + scrollY, width, height}], scroll: false, truncated: false};
        }
        const page = {width: document.documentElement.scrollWidth, height: document.documentElement.scrollHeight};
        const left = Math.max(0, rect.left + scrollX), top = Math.max(0, rect.top + scrollY);
        let width = Math.min(page.width, rect.right + scrollX) - left, height = Math.min(page.height, rect.bottom + scrollY) - top;
        const columns = Math.ceil(width / view.width), rows = Math.ceil(height / view.height);
        const keptColumns = Math.min(columns, TILE_LIMIT), keptRows = Math.min(rows, Math.max(1, Math.floor(TILE_LIMIT / keptColumns)));
        width = Math.min(width, keptColumns * view.width);
        height = Math.min(height, keptRows * view.height);
        const tiles = [];
        for (let row = 0; row < keptRows; ++row) {
            for (let column = 0; column < keptColumns; ++column) {
                const x = left + column * view.width, y = top + row * view.height;
                tiles.push({x, y, width: Math.min(view.width, left + width - x), height: Math.min(view.height, top + height - y)});
            }
        }
        return {size: {width, height}, tiles, scroll: true, truncated: keptColumns < columns || keptRows < rows};
    }

    // Scroll the window to each tile and let the background script stitch them into one PNG.
    // Hide the review UI so the screenshot shows only the page. Returns {shot, truncated} or {error};
    // both are empty when nothing of the element can be shown.
    async function captureElement(element) {
        const {size, tiles, scroll, truncated} = planTiles(element);
        if (size.width < 1 || size.height < 1) return {};
        const viewport = {width: innerWidth, height: innerHeight};
        const origin = {left: scrollX, top: scrollY};
        let hidden = [];
        host.style.visibility = 'hidden';
        try {
            await ask({type: MESSAGE.captureStart, size, viewport});
            for (const [index, tile] of tiles.entries()) {
                if (index === 1) hidden = hideOverlays(element);
                if (scroll) window.scrollTo({left: tile.x, top: tile.y, behavior: 'instant'});
                await nextFrame();
                await nextFrame();
                const rect = {x: tile.x - scrollX, y: tile.y - scrollY, width: tile.width, height: tile.height};
                const view = document.documentElement;
                if (rect.x < -1 || rect.y < -1 || rect.x + rect.width > view.clientWidth + 1 || rect.y + rect.height > view.clientHeight + 1)
                    throw new Error(ERROR.captureScroll);
                await ask({type: MESSAGE.captureTile, rect, at: {x: tile.x - tiles[0].x, y: tile.y - tiles[0].y}});
            }
            const shot = await ask({type: MESSAGE.captureFinish});
            return shot ? {shot, truncated} : {};
        } catch (error) {
            // Drop any tiles the background script still holds for this tab.
            await ask({type: MESSAGE.captureFinish}).catch(() => {});
            return {error: error.message};
        } finally {
            restoreOverlays(hidden);
            if (scroll) window.scrollTo({left: origin.left, top: origin.top, behavior: 'instant'});
            host.style.visibility = '';
        }
    }

    async function openComposer(target, rect, element = null) {
        outline.style.display = 'none';
        draft = {target, rect, image: null, nonce: newNonce(), sending: false, note: null};
        const own = draft;
        $('target').textContent = element ? target.selector : '"' + clip(target.text, 80) + '"';
        $('target').title = target.text;
        $('shot').hidden = true;
        prompt.value = '';
        lockComment(false);
        showMic(comment, MIC.idle);
        if (element) {
            const {shot, error, truncated} = await captureElement(element);
            if (draft !== own) return;
            if (error) draft.note = {text: error, error: true};
            if (truncated) draft.note = {text: TRUNCATED_NOTE, error: false};
            if (shot) {
                draft.image = shot.image;
                $('thumb').src = shot.image;
                $('shot').hidden = false;
            }
        }
        showNote(comment);
        composer.style.display = 'block';
        placeComposer(rect);
        prompt.focus();
    }

    // The text below the field while nothing happens, for example a problem with the screenshot.
    function showNote(box) {
        const {text, error} = box.note();
        setStatus(box, text, error);
    }

    function showMic({mic}, {name, label}) {
        mic.className = name;
        mic.title = label;
        mic.setAttribute('aria-label', label);
        mic.setAttribute('aria-pressed', String(name === MIC.recording.name));
        mic.disabled = name === MIC.finishing.name;
    }

    // Put a text into the field, with a space on each side. A caret at this place moves with it.
    function insert({field}, at, text) {
        const {value, selectionStart, selectionEnd} = field;
        const before = at && !/[ \n\t]$/.test(value.slice(0, at)) ? ' ' : '';
        const after = at < value.length && !/^[ \n\t]/.test(value.slice(at)) ? ' ' : '';
        const follows = selectionStart === at && selectionEnd === at;
        field.setRangeText(before + text + after, at, at, follows ? 'end' : 'preserve');
        if (follows && at === value.length) field.scrollTop = field.scrollHeight;
    }

    // When the user began to say a text that comes now. After a stop there is no pause.
    function spokenFrom(length) {
        const now = Date.now(), time = length * SPEECH.characterMs;
        const pause = time < SPEECH.shortMs ? SPEECH.shortPauseMs : SPEECH.pauseMs;
        const end = voice.stopping ? Math.min(voice.stoppedAt, now - SPEECH.transcriptionMs) : now - SPEECH.transcriptionMs - pause;
        return Math.max(voice.spokenAt, end - time);
    }

    // Add spoken text at the end. The app does the same. If the user clicked while saying it, it comes before the marker
    // of the first of these clicks. The text before it already has its place, so older clicks do not count.
    function appendSpoken(text) {
        const {box} = voice;
        const spoken = text.replace(/^[ \n\r\t]+|[ \n\r\t]+$/g, '').replace(/[\x00-\x1f\x7f]/g, ' ');
        if (!spoken) return;
        const begin = spokenFrom(spoken.length);
        voice.spokenAt = Date.now();
        const click = elements.findIndex(({clickedAt}) => clickedAt > begin);
        const at = click < 0 ? -1 : box.field.value.indexOf(marker(click));
        insert(box, at < 0 ? box.field.value.length : at, spoken);
        box.changed();
    }

    // Closing the port cancels a recording that still runs. Text that is not here yet is lost.
    function endVoice() {
        if (!voice) return;
        const {box, port} = voice;
        voice = null;
        port.disconnect();
        showMic(box, MIC.idle);
    }

    function startVoice(box) {
        const own = {box, port: chrome.runtime.connect({name: VOICE_PORT}), stopping: false, sends: false, heard: false,
            spokenAt: Date.now(), stoppedAt: 0};
        const fail = error => {
            endVoice();
            setStatus(box, error, true);
        };
        voice = own;
        own.port.onMessage.addListener(({text, error}) => {
            if (voice !== own) return;
            if (error !== undefined) return fail(error);
            if (text !== undefined) {
                own.heard = true;
                return appendSpoken(text);
            }
            endVoice();
            showNote(box);
            if (!own.sends) return;
            if (own.heard || box.field.value.trim()) box.send();
            else setStatus(box, 'No speech was heard.', true);
        });
        own.port.onDisconnect.addListener(() => {
            if (voice === own) fail(ERROR.lost);
        });
        showMic(box, MIC.recording);
        setStatus(box, 'Recording...');
    }

    // The rest of the text still comes. sends: send the text after it.
    function stopVoice(sends = false) {
        voice.sends ||= sends;
        if (voice.stopping) return;
        voice.stopping = true;
        voice.stoppedAt = Date.now();
        voice.port.postMessage({type: NATIVE.voiceStop});
        showMic(voice.box, MIC.finishing);
        setStatus(voice.box, 'Finishing...');
    }

    function toggleVoice(box) {
        if (voice) stopVoice();
        else startVoice(box);
        box.field.focus();
    }

    // The heading of the element in the ticket has the same number.
    const marker = index => `[Element #${index + 1}]`;

    function showPalette() {
        $('office').textContent = $('office').title = (active ? '' : 'Paused: ') + officeName;
        $('single').setAttribute('aria-pressed', String(!builds));
        $('build').setAttribute('aria-pressed', String(builds));
        $('toggle').textContent = active ? 'Pause' : 'Resume';
        builder.style.display = active && builds && !draft ? 'block' : 'none';
        placePalette();
    }

    function showElements() {
        $('elements').replaceChildren();
        for (const [index, element] of elements.entries()) {
            const chip = document.createElement('div'), name = document.createElement('span'), remove = document.createElement('button');
            name.textContent = `#${index + 1} ${element.label}`;
            name.title = element.label;
            remove.type = 'button';
            remove.textContent = '\u00d7';
            remove.title = 'Remove';
            remove.setAttribute('aria-label', `Remove element ${index + 1}`);
            remove.addEventListener('click', event => {
                if (!event.isTrusted || busy) return;
                removeElement(element);
                report.field.focus();
            });
            chip.append(name, remove);
            $('elements').append(chip);
        }
    }

    // Change the draft in the background script. Its answers come in the order of the changes.
    function change(message) {
        return ask(message).catch(error => setStatus(report, error.message, true));
    }

    function savePrompt() {
        change({type: MESSAGE.draftPrompt, prompt: report.field.value});
    }

    function setBusy(value) {
        busy = value;
        for (const control of [report.field, report.mic, $('clear'), $('send')]) control.disabled = value;
    }

    // Another page of the tab can have changed the draft. Without it, the numbers of new elements would be wrong,
    // so the box stays locked after an error.
    async function loadBuilder() {
        setBusy(true);
        try {
            await captures;
            const saved = await ask({type: MESSAGE.draftRead});
            const {field} = report;
            field.value = saved.prompt;
            field.selectionStart = field.selectionEnd = saved.prompt.length;
            elements = saved.elements.map(({id, selector, text}) => ({id, label: text || selector}));
            newest = null;
            showElements();
            setBusy(false);
        } catch (error) {
            setStatus(report, error.message, true);
        }
    }

    // The browser shows an old page again, with its old draft.
    function onShow(event) {
        if (event.persisted && builds) loadBuilder();
    }

    // Put the marker into the text at once. The screenshot follows.
    function addElement(target, node) {
        const element = {id: newNonce(), label: target.text || target.selector, clickedAt: Date.now()};
        elements.push(element);
        newest = element;
        outline.style.display = 'none';
        insert(report, report.field.selectionStart, marker(elements.length - 1));
        if (report.field.selectionStart === report.field.value.length) insertSpace();
        if (!voice) showNote(report);
        showElements();
        savePrompt();
        captures = captures.then(() => captureClick(element, target, node));
    }

    // The user can type the next word at once.
    function insertSpace() {
        const {field} = report, end = field.value.length;
        field.setRangeText(' ', end, end, 'end');
    }

    async function captureClick(element, target, node) {
        if (!elements.includes(element)) return;
        const {shot, error, truncated} = node ? await captureElement(node) : {};
        report.field.focus();
        if (!elements.includes(element)) return;
        try {
            const {dropped} = await ask({type: MESSAGE.draftAdd,
                element: {id: element.id, title: document.title, target, image: shot?.image ?? null}});
            const name = marker(elements.indexOf(element));
            if (dropped) setStatus(report, `${name} has no screenshot. A ticket has at most ${DRAFT_SCREENSHOTS}.`, true);
            else if (error) setStatus(report, error, true);
            else if (truncated) setStatus(report, TRUNCATED_NOTE);
        } catch (error) {
            removeElement(element);
            setStatus(report, error.message, true);
        }
    }

    // Remove the marker too, and give the later elements their new numbers.
    function removeElement(element) {
        const index = elements.indexOf(element);
        if (index < 0) return;
        const renumber = text => text.replace(/\[Element #(\d+)\] ?/g, (found, digits) => {
            const number = Number(digits) - 1;
            if (number === index) return '';
            return number > index && number < elements.length ? found.replace(digits, String(number)) : found;
        });
        const {field} = report;
        const caret = renumber(field.value.slice(0, field.selectionStart)).length;
        field.value = renumber(field.value);
        field.selectionStart = field.selectionEnd = caret;
        elements.splice(index, 1);
        if (newest === element) newest = null;
        showElements();
        if (!voice) showNote(report);
        change({type: MESSAGE.draftRemove, id: element.id});
        savePrompt();
    }

    function emptyBuilder() {
        elements = [];
        newest = null;
        report.field.value = '';
        showElements();
    }

    async function sendBuilder() {
        if (busy) return;
        if (voice) return stopVoice(true);
        if (!report.field.value.trim()) return setStatus(report, 'Type feedback first.', true);
        const count = elements.length;
        setBusy(true);
        newest = null;
        setStatus(report, 'Sending to ' + officeName + '...');
        const tell = (text, error) => {
            if (builder.style.display === 'none') notice(text);
            else setStatus(report, text, error);
        };
        try {
            await captures;
            // An element did not get into the draft. The box shows the reason.
            if (elements.length < count) return setBusy(false);
            const {ticket, office} = await ask({type: MESSAGE.draftSend, title: document.title});
            emptyBuilder();
            tell(`Ticket #${ticket} created in ${office}`, false);
        } catch (error) {
            tell(`Not sent to ${officeName}: ${error.message}`, true);
        }
        setBusy(false);
        if (builder.style.display !== 'none') report.field.focus();
    }

    function closeComposer() {
        endVoice();
        draft = null;
        composer.style.display = 'none';
        getSelection()?.removeAllRanges();
        showPalette();
    }

    function lockComment(value) {
        for (const control of [prompt, mic, $('remove'), $('cancel'), $('submit')]) control.disabled = value;
    }

    function send() {
        if (!draft || draft.sending) return;
        if (voice) return stopVoice(true);
        const text = prompt.value.trim();
        if (!text) return setStatus(comment, 'Type feedback first.', true);
        const own = draft;
        own.sending = true;
        lockComment(true);
        setStatus(comment, 'Sending to ' + officeName + '...');
        const port = chrome.runtime.connect({name: SEND_PORT});
        let finished = false;
        // A retry has the same nonce, so a comment whose answer was lost makes no second ticket.
        const fail = error => {
            finished = true;
            own.sending = false;
            if (draft !== own) return notice(`Not sent to ${officeName}: ${error}`);
            lockComment(false);
            prompt.focus();
            setStatus(comment, error, true);
        };
        port.onMessage.addListener(({status: state, error, ticket, office}) => {
            port.disconnect();
            if (state !== STATUS.created) return fail(error);
            finished = true;
            if (draft === own) closeComposer();
            notice(`Ticket #${ticket} created in ${office}`);
        });
        port.onDisconnect.addListener(() => {
            if (!finished) fail(ERROR.lost);
        });
        port.postMessage({
            nonce: own.nonce,
            prompt: text,
            title: document.title,
            target: own.target,
            image: own.image,
        });
    }

    function selectionTarget() {
        const selection = getSelection();
        if (!selection || selection.isCollapsed || !selection.rangeCount) return null;
        const text = selection.toString().trim();
        if (!text) return null;
        const range = selection.getRangeAt(0);
        return {target: targetFor(blockOf(range), clip(text, TEXT_LIMIT)), rect: range.getBoundingClientRect()};
    }

    function onMove(event) {
        if (!active || draft || busy && builds || isOurs(event)) return;
        const element = event.target instanceof Element ? event.target : null;
        if (!element || element === document.documentElement) {
            outline.style.display = 'none';
            hovered = null;
            return;
        }
        hovered = element;
        place(outline, element.getBoundingClientRect());
        outline.style.display = 'block';
    }

    // Keep page handlers from acting on review clicks. Mouse down stays default so text selection works.
    function onBlocked(event) {
        if (!active || isOurs(event)) return;
        event.stopImmediatePropagation();
        if (event.type === 'contextmenu' || event.type === 'auxclick') event.preventDefault();
    }

    function onClick(event) {
        if (!active || isOurs(event)) return;
        event.preventDefault();
        event.stopImmediatePropagation();
        // An open draft stays until the user sends it or presses Esc.
        if (draft || busy && builds || !event.isTrusted) return;
        const selected = selectionTarget();
        if (selected && builds) {
            getSelection().removeAllRanges();
            return addElement(selected.target, null);
        }
        if (selected) return openComposer(selected.target, selected.rect);
        const element = event.target instanceof Element ? event.target : null;
        if (!element || element === document.documentElement) return;
        const target = targetFor(element, labelFor(element));
        if (builds) addElement(target, element);
        else openComposer(target, element.getBoundingClientRect(), element);
    }

    // Listen on the textarea. Outside the closed shadow root, the event path stops at the host.
    function onKey(event) {
        event.stopPropagation();
        if (!active || !draft || event.type !== 'keydown' || event.isComposing || !event.isTrusted) return;
        if (event.key === 'Escape') {
            event.preventDefault();
            if (!draft.sending) closeComposer();
        } else if (event.key === 'Enter' && !event.shiftKey) {
            event.preventDefault();
            send();
        }
    }

    function onBuilderKey(event) {
        event.stopPropagation();
        if (!active || event.type !== 'keydown' || event.isComposing || !event.isTrusted) return;
        if (event.key === 'Enter' && !event.shiftKey) {
            event.preventDefault();
            sendBuilder();
        }
    }

    // Esc after a click removes the element. The focus can be in the page or in the box.
    function onEscape(event) {
        if (event.key !== 'Escape' || !newest || draft || busy || !event.isTrusted) return;
        event.preventDefault();
        event.stopImmediatePropagation();
        removeElement(newest);
    }

    function onViewport() {
        if (!active) return;
        if (hovered && !draft) place(outline, hovered.getBoundingClientRect());
    }

    function onLeave() {
        if (!voice) return;
        const {box} = voice;
        endVoice();
        showNote(box);
    }

    function setMode(value) {
        if (builds !== value && voice?.box === report) onLeave();
        builds = value;
        showPalette();
        if (value) loadBuilder();
    }

    // Ask the background script to change the pin. It tells this page and the badge.
    function control(type, more = {}) {
        ask({type, ...more}).catch(error => notice(error.message));
    }

    function activate({office, paused, builder, place}) {
        officeName = String(office);
        spot = place ?? null;
        document.documentElement.append(host);
        addEventListener('resize', placePalette);
        if (paused) pause();
        else resume();
        setMode(Boolean(builder));
    }

    function resume() {
        if (active) return;
        active = true;
        addEventListener('mousemove', onMove, true);
        addEventListener('click', onClick, true);
        addEventListener('keydown', onEscape, true);
        for (const type of BLOCKED_EVENTS) addEventListener(type, onBlocked, true);
        addEventListener('scroll', onViewport, true);
        addEventListener('resize', onViewport, true);
        // The browser can keep the page and show it again later. The comment stays, but not the recording.
        addEventListener('pagehide', onLeave, true);
        addEventListener('pageshow', onShow, true);
    }

    // The page gets its clicks back. The palette stays.
    function pause() {
        if (!active) return;
        active = false;
        if (draft) closeComposer();
        onLeave();
        newest = null;
        showPalette();
        outline.style.display = 'none';
        hovered = null;
        removeEventListener('mousemove', onMove, true);
        removeEventListener('click', onClick, true);
        removeEventListener('keydown', onEscape, true);
        for (const type of BLOCKED_EVENTS) removeEventListener(type, onBlocked, true);
        removeEventListener('scroll', onViewport, true);
        removeEventListener('resize', onViewport, true);
        removeEventListener('pagehide', onLeave, true);
        removeEventListener('pageshow', onShow, true);
    }

    function deactivate() {
        pause();
        // Stop also deletes the draft in the background script.
        emptyBuilder();
        builds = false;
        removeEventListener('resize', placePalette);
        host.remove();
    }

    // The elements and a larger field change the size of the palette.
    new ResizeObserver(placePalette).observe(palette);

    // A menu of the page that closes on a click outside of it stays open while the user works in the palette. Only the
    // listeners of the page for the capture phase still get these events.
    for (const type of OWN_EVENTS) host.addEventListener(type, event => event.stopPropagation());

    // The bar moves the palette. The pointer is captured, so a fast move does not lose it.
    bar.addEventListener('pointerdown', event => {
        if (!event.isTrusted || event.button !== 0 || event.target.closest('button')) return;
        const {left, top} = palette.getBoundingClientRect();
        drag = {x: event.clientX - left, y: event.clientY - top};
        bar.setPointerCapture(event.pointerId);
        bar.className = 'dragged';
    });
    // Without this, the field loses its focus.
    bar.addEventListener('mousedown', event => event.preventDefault());
    bar.addEventListener('pointermove', event => {
        if (!drag) return;
        spot = {x: event.clientX - drag.x, y: event.clientY - drag.y};
        placePalette();
    });
    bar.addEventListener('lostpointercapture', () => {
        bar.className = '';
        if (!drag) return;
        drag = null;
        if (!spot) return;
        const {left, top} = palette.getBoundingClientRect();
        spot = {x: left, y: top};
        control(MESSAGE.place, spot);
    });
    const buttons = {
        single: () => control(MESSAGE.mode, {builder: false}),
        build: () => control(MESSAGE.mode, {builder: true}),
        toggle: () => control(active ? MESSAGE.pause : MESSAGE.resume),
        stop: () => control(MESSAGE.unpin),
        cancel: () => {
            if (draft && !draft.sending) closeComposer();
        },
        submit: send,
    };
    for (const [id, run] of Object.entries(buttons)) {
        $(id).addEventListener('click', event => {
            if (event.isTrusted) run();
        });
    }

    for (const type of ['keydown', 'keyup', 'keypress']) {
        prompt.addEventListener(type, onKey);
        report.field.addEventListener(type, onBuilderKey);
    }
    report.field.addEventListener('input', () => {
        newest = null;
        if (!voice) showNote(report);
        savePrompt();
    });
    $('speak').addEventListener('click', event => {
        if (event.isTrusted && !busy) toggleVoice(report);
    });
    $('send').addEventListener('click', event => {
        if (event.isTrusted) sendBuilder();
    });
    $('clear').addEventListener('click', event => {
        if (!event.isTrusted || busy) return;
        onLeave();
        emptyBuilder();
        // An element that is on its way gets its place before this message, so nothing of it stays.
        change({type: MESSAGE.draftClear});
        report.field.focus();
    });
    $('remove').addEventListener('click', () => {
        if (!draft || draft.sending) return;
        draft.image = null;
        $('shot').hidden = true;
        prompt.focus();
    });

    mic.addEventListener('click', event => {
        if (!draft || draft.sending || !event.isTrusted) return;
        toggleVoice(comment);
    });

    chrome.runtime.onMessage.addListener(message => {
        if (message?.type === MESSAGE.activate) activate(message);
        else if (message?.type === MESSAGE.mode) setMode(Boolean(message.builder));
        else if (message?.type === MESSAGE.pause) pause();
        else if (message?.type === MESSAGE.deactivate) deactivate();
    });
    globalThis.ClankerOfficeDesign = {activate, pause, deactivate};
})();
