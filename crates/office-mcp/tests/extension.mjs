// The scripts of the extension in one page with the old Clanker Review extension, without a browser.
// The page, the events and the browser API are small fakes. `extension.rs` starts this file.
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import test from 'node:test';
import vm from 'node:vm';

const folder = import.meta.dirname;
const OFFICE = {name: 'office', folder: `${folder}/../../../extension`, element: 'clanker-office-design'};
const CLANKER = {name: 'clanker', folder: `${folder}/fixtures/clanker-review`, element: 'clanker-review'};

// The elements with an ID. The first use makes one.
function parts() {
    const known = new Map();
    return {getElementById: id => known.get(id) ?? known.set(id, new Element()).get(id)};
}

class Element {
    constructor(localName = 'div') {
        const classes = new Set();
        Object.assign(this, {localName, nodeType: 1, style: {}, listeners: [], parentElement: null, value: '', id: '',
            children: [], textContent: '', selectionStart: 0, selectionEnd: 0, offsetWidth: 0, offsetHeight: 0, outerHTML: `<${localName}></${localName}>`, classList: {add: name => classes.add(name), contains: name => classes.has(name)}});
    }
    attachShadow() {
        this.parts = parts();
        return this.parts;
    }
    addEventListener(type, listener) { this.listeners.push([type, listener]); }
    getAttribute() { return null; }
    setAttribute(name, value) { this[name] = value; }
    setRangeText(text, start, end, mode) {
        this.value = this.value.slice(0, start) + text + this.value.slice(end);
        if (mode === 'end') this.selectionStart = this.selectionEnd = start + text.length;
        else for (const caret of ['selectionStart', 'selectionEnd']) if (this[caret] > start) this[caret] += text.length;
    }
    getBoundingClientRect() { return {x: 10, y: 10, left: 10, top: 10, right: 60, bottom: 30, width: 50, height: 20}; }
    focus() {}
    closest() { return null; }
    setPointerCapture() {}
    append(...children) { this.children.push(...children); }
    replaceChildren() { this.children = []; }
    // Call the listeners as a browser does for an event of the user.
    fire(type, more = {}) {
        const event = {type, isTrusted: true, preventDefault() {}, stopPropagation() {}, ...more};
        for (const [name, listener] of this.listeners) if (name === type) listener(event);
    }
}

// What the scripts of all extensions share: the document and the events of the window.
class Page {
    constructor() {
        this.hosts = [];
        this.listeners = [];
        this.root = new Element('html');
        Object.assign(this.root, {clientWidth: 800, clientHeight: 600, append: host => {
            if (!this.hosts.includes(host)) this.hosts.push(host);
        }});
        this.document = {
            title: 'Shop',
            documentElement: this.root,
            querySelectorAll: () => [],
            createElement: name => {
                const element = new Element(name);
                element.remove = () => { this.hosts = this.hosts.filter(host => host !== element); };
                return element;
            },
        };
    }
    names() { return this.hosts.map(host => host.localName); }
    // Call the listeners in their order, as a browser does in the capture phase of the window.
    fire(type, target) {
        const event = {type, target, isTrusted: true, prevented: false, stopped: false, composedPath: () => [target],
            preventDefault() { this.prevented = true; }, stopImmediatePropagation() { this.stopped = true; }, stopPropagation() {}};
        for (const [name, listener] of [...this.listeners]) if (name === type && !event.stopped) listener(event);
        return event;
    }
}

// One world of a content script: its globals and its API.
function world(page) {
    const context = {messages: [], ports: [], asked: []};
    context.chrome = {runtime: {
        onMessage: {addListener: listener => context.messages.push(listener)},
        sendMessage: async message => { context.asked.push(message.type); return {ok: true, value: null}; },
        connect: ({name}) => {
            const port = {name, sent: [], open: true, onDisconnect: {addListener: listener => { port.lose = listener; }},
                disconnect() { port.open = false; },
                onMessage: {addListener: listener => { port.answer = listener; }}};
            port.postMessage = message => port.sent.push(message);
            context.ports.push(port);
            return port;
        },
    }};
    return vm.createContext(Object.assign(context, {
        ResizeObserver: class { constructor(run) { context.resized = run; } observe() {} },
        Element, crypto, document: page.document, Node: {ELEMENT_NODE: 1}, CSS: {escape: text => text},
        innerWidth: 800, innerHeight: 600, scrollX: 0, scrollY: 0, setTimeout: () => 0, clearTimeout: () => {},
        getSelection: () => page.selection ?? null, requestAnimationFrame: run => queueMicrotask(run),
        addEventListener: (type, listener) => page.listeners.push([type, listener]),
        removeEventListener: (type, listener) => {
            page.listeners = page.listeners.filter(([name, known]) => name !== type || known !== listener);
        },
    }));
}

function load(context, extension, files) {
    for (const file of files) vm.runInContext(readFileSync(`${extension.folder}/${file}`, 'utf8'), context, file);
    return context;
}

const CONTENT = ['protocol.js', 'content.js'];
const message = (extension, action, more = {}) =>
    ({type: `${extension === OFFICE ? 'clanker-office-design' : 'clanker'}-${action}`, ...more});

// Each extension gets the messages of both. A browser never does this, so it is the worst case.
function tell(contexts, sent) {
    for (const context of contexts) for (const listener of context.messages) listener(sent);
}

for (const order of [[OFFICE, CLANKER], [CLANKER, OFFICE]]) {
    test(`each extension has its own page parts, ${order[0].name} first`, () => {
        const page = new Page();
        const contexts = order.map(extension => load(world(page), extension, CONTENT));
        tell(contexts, message(OFFICE, 'activate', {office: 'shop'}));
        assert.deepEqual(page.names(), [OFFICE.element]);
        tell(contexts, message(CLANKER, 'activate', {agent: 'Bob'}));
        assert.deepEqual(page.names(), [OFFICE.element, CLANKER.element]);
        tell(contexts, message(OFFICE, 'deactivate'));
        assert.deepEqual(page.names(), [CLANKER.element]);
        assert.ok(page.fire('click', new Element()).prevented, 'the other extension still reviews');
        tell(contexts, message(CLANKER, 'deactivate'));
        assert.deepEqual(page.names(), []);
        assert.equal(page.listeners.length, 0);
        assert.ok(!page.fire('click', new Element()).prevented);
    });

    test(`a paused extension does not disturb the other one, ${order[0].name} first`, async () => {
        const page = new Page();
        const contexts = order.map(extension => load(world(page), extension, CONTENT));
        const office = contexts[order.indexOf(OFFICE)], clanker = contexts[order.indexOf(CLANKER)];
        tell(contexts, message(CLANKER, 'activate', {agent: 'Bob'}));
        tell(contexts, message(CLANKER, 'pause'));
        tell(contexts, message(OFFICE, 'activate', {office: 'shop'}));
        page.fire('click', new Element('button'));
        await new Promise(resolve => setImmediate(resolve));
        assert.deepEqual(office.asked, ['start', 'tile', 'finish'].map(step => `clanker-office-design-capture-${step}`));
        assert.deepEqual(clanker.asked, []);
    });
}

test('both extensions work in one world', () => {
    const page = new Page();
    const context = world(page);
    for (const extension of [CLANKER, OFFICE]) load(context, extension, CONTENT);
    assert.ok(context.ClankerReview && context.ClankerOfficeDesign);
    assert.notEqual(context.ClankerProtocol, context.ClankerOfficeDesignProtocol);
    tell([context], message(OFFICE, 'activate', {office: 'shop'}));
    assert.deepEqual(page.names(), [OFFICE.element]);
    load(context, OFFICE, CONTENT.slice(1));
    assert.equal(context.messages.length, 2, 'a second load does nothing');
});

test('the names of the protocols are different', () => {
    const [office, clanker] = [OFFICE, CLANKER].map(extension => load(world(new Page()), extension, ['protocol.js']));
    const mine = office.ClankerOfficeDesignProtocol, old = clanker.ClankerProtocol;
    const used = new Set(Object.values(old.MESSAGE));
    for (const name of Object.values(mine.MESSAGE)) assert.ok(!used.has(name), name);
    assert.equal(mine.HOST, 'com.clanker.office_design');
    assert.notEqual(mine.HOST, old.HOST);
    assert.equal(new Set([mine.SEND_PORT, mine.VOICE_PORT, old.SEND_PORT]).size, 3);
    assert.ok(mine.PIN_PREFIX.startsWith('clanker-office-design'));
});

// The part of IndexedDB that the background script uses. The data is in a map.
function database(shots) {
    const later = (request, name) => (queueMicrotask(() => request[name]?.()), request);
    const store = {
        get: id => ({result: shots.get(id)}), put: (value, id) => ({result: shots.set(id, value) && id}),
        delete: id => ({result: void shots.delete(id)}), clear: () => ({result: shots.clear()}),
    };
    const db = {createObjectStore() {}, close() {}, transaction: () => later({objectStore: () => store}, 'oncomplete')};
    return {open: () => later({result: db}, 'onsuccess')};
}

// A background script with storage that both extensions share. `answer` makes the frame of the native host.
// `shots` has the screenshots of the drafts, and `told` gets the messages to the pages.
function background(extension, storage, native, answer = () => ({type: 'floors.list', floors: []}), badge = [], shots = new Map(), told = []) {
    const events = {};
    const event = name => ({addListener: listener => { events[name] = listener; }});
    const context = vm.createContext({events, crypto, TextEncoder, indexedDB: database(shots)});
    context.importScripts = file => load(context, extension, [file]);
    context.chrome = {
        storage: {session: {
            get: async key => ({[key]: storage.get(key)}),
            set: async values => { for (const [key, value] of Object.entries(values)) storage.set(key, value); },
            remove: async key => storage.delete(key),
        }},
        action: {setBadgeBackgroundColor: async () => {}, setBadgeText: async ({text}) => { badge.push(text); }, getBadgeText: async () => badge.at(-1) ?? ''},
        scripting: {executeScript: async () => {}},
        tabs: {sendMessage: async (tabId, sent) => { told.push(plain(sent)); }, onRemoved: event('removed'), onUpdated: event('updated')},
        runtime: {
            getURL: () => 'chrome-extension://own/', onMessage: event('message'), onConnect: event('connect'),
            onStartup: event('startup'), onInstalled: event('installed'),
            connectNative: host => {
                native.push(host);
                let listener;
                return {onMessage: {addListener: added => { listener = added; }}, onDisconnect: {addListener() {}},
                    postMessage: sent => queueMicrotask(() => {
                        const frame = answer(sent);
                        if (frame) listener(frame);
                    }), disconnect() {}};
            },
        },
    };
    load(context, extension, ['background.js']);
    const ask = sent => new Promise(resolve => events.message(sent, {url: 'chrome-extension://own/popup.html'}, resolve));
    // Send the draft of a page. The result is the message to the page.
    ask.send = (tabId, draft) => new Promise(resolve => {
        let listener;
        events.connect({name: 'clanker-office-design-send', sender: {tab: {id: tabId}, url: 'https://example.com/'},
            onMessage: {addListener: added => { listener = added; }}, postMessage: resolve, disconnect() {}});
        listener(draft);
    });
    ask.context = context;
    return ask;
}

test('the background scripts have their own pins, hosts and messages', async () => {
    const storage = new Map(), native = [];
    const office = background(OFFICE, storage, native), clanker = background(CLANKER, storage, native);
    const recipient = {workspace: {id: 1, path: '/work'}, agent: {id: 1, name: 'Bob'}};
    const floor = {id: 1, path: '/work/shop', name: 'shop'};
    assert.ok((await office(message(OFFICE, 'pin', {tabId: 7, floor}))).ok);
    assert.ok((await clanker(message(CLANKER, 'pin', {tabId: 7, recipient}))).ok);
    assert.equal((await office(message(OFFICE, 'pinned', {tabId: 7}))).value.floor.name, 'shop');
    assert.ok((await clanker(message(CLANKER, 'unpin', {tabId: 7}))).ok);
    assert.equal((await office(message(OFFICE, 'pinned', {tabId: 7}))).value.floor.name, 'shop');
    assert.ok(!(await office(message(CLANKER, 'agents'))).ok);
    assert.ok(!(await clanker(message(OFFICE, 'floors'))).ok);
    assert.ok((await office(message(OFFICE, 'floors'))).ok);
    assert.deepEqual(native, ['com.clanker.office_design']);
});

test('a comment makes a ticket in the office of its tab', async () => {
    const floor = {id: 2, path: '/work/shop', name: 'shop'};
    const sent = [], badge = [];
    let answer = {status: 'created', ticket: 12, office: 'shop'};
    const office = background(OFFICE, new Map(), [], message => {
        sent.push(message);
        return {type: 'status', nonce: message.nonce, ...answer};
    }, badge);
    const draft = {nonce: 'n1', prompt: 'Make it red', title: 'Shop', target: {selector: 'a', text: 'Buy', html: '<a>Buy</a>', html_length: 10}, image: null};
    // The results are of another world, so compare their JSON.
    const result = async () => JSON.parse(JSON.stringify(await office.send(7, draft)));
    assert.deepEqual(await result(), {status: 'failed', error: 'Choose an office for this tab first.'});
    assert.deepEqual(sent, []);
    await office(message(OFFICE, 'pin', {tabId: 7, floor}));
    assert.deepEqual(await result(), {status: 'created', ticket: 12, office: 'shop'});
    assert.deepEqual(JSON.parse(JSON.stringify(sent)), [{type: 'browser.send', nonce: 'n1', floor: 2, path: '/work/shop',
        prompt: 'Make it red', url: 'https://example.com/', title: 'Shop', target: draft.target}]);
    answer = {status: 'failed', error: 'Could not save the tickets.'};
    assert.deepEqual(await result(), answer);
    await office(message(OFFICE, 'pause', {tabId: 7}));
    await office(message(OFFICE, 'resume', {tabId: 7}));
    await office(message(OFFICE, 'unpin', {tabId: 7}));
    assert.deepEqual(badge, ['ON', '||', 'ON', '']);
});

test('the page shows the number of the ticket, and a retry is the same comment', async () => {
    const page = new Page();
    const context = load(world(page), OFFICE, CONTENT);
    tell([context], message(OFFICE, 'activate', {office: 'shop'}));
    page.fire('click', new Element('button'));
    await new Promise(resolve => setImmediate(resolve));
    const part = id => page.hosts[0].parts.getElementById(id);
    const enter = () => part('prompt').fire('keydown', {key: 'Enter'});
    enter();
    assert.equal(part('status').textContent, 'Type feedback first.');
    part('prompt').value = 'a'.repeat(100000);
    enter();
    assert.equal(part('status').textContent, 'Sending to shop...');
    assert.equal(context.ports[0].sent[0].prompt.length, 100000);
    context.ports[0].answer({status: 'failed', error: 'Lost.'});
    assert.equal(part('status').textContent, 'Lost.');
    enter();
    assert.equal(context.ports[1].sent[0].nonce, context.ports[0].sent[0].nonce);
    context.ports[1].answer({status: 'created', ticket: 12, office: 'shop'});
    assert.equal(part('toast').textContent, 'Ticket #12 created in shop');
    assert.equal(part('composer').style.display, 'none');
});

// A page with an open comment on a button.
async function comment() {
    const page = new Page();
    const context = load(world(page), OFFICE, CONTENT);
    tell([context], message(OFFICE, 'activate', {office: 'shop'}));
    page.fire('click', new Element('button'));
    await new Promise(resolve => setImmediate(resolve));
    const [host] = page.hosts;
    const part = id => host.parts.getElementById(id);
    const type = text => Object.assign(part('prompt'), {value: text, selectionStart: text.length, selectionEnd: text.length});
    type('');
    return {page, context, part, type, ports: context.ports, key: key => part('prompt').fire('keydown', {key}),
        shown: () => [part('mic').className, part('status').textContent, part('status').className.replace(/^status ?/, '')]};
}

const HINT = '';
const STOP = [{type: 'voice.stop'}];
const plain = value => JSON.parse(JSON.stringify(value));

test('the microphone button writes the speech into the comment', async () => {
    const {part, type, ports, shown} = await comment();
    assert.deepEqual(shown(), ['idle', HINT, '']);
    part('mic').fire('click', {isTrusted: false});
    assert.equal(ports.length, 0, 'a script does not start the microphone');
    type('Make it');
    part('mic').fire('click');
    assert.equal(ports[0].name, 'clanker-office-design-voice');
    assert.deepEqual(shown(), ['recording', 'Recording...', '']);
    assert.equal(part('mic')['aria-pressed'], 'true');
    ports[0].answer({text: ' red\nand '});
    assert.equal(part('prompt').value, 'Make it red and');
    assert.equal(part('prompt').selectionEnd, 15);
    // The user goes back in the text. The caret stays there.
    Object.assign(part('prompt'), {selectionStart: 4, selectionEnd: 4});
    part('mic').fire('click');
    assert.deepEqual(plain(ports[0].sent), STOP);
    assert.deepEqual(shown(), ['finishing', 'Finishing...', '']);
    assert.ok(part('mic').disabled && ports[0].open);
    ports[0].answer({text: 'big.'});
    ports[0].answer({text: '  '});
    ports[0].answer({done: true});
    assert.equal(part('prompt').value, 'Make it red and big.');
    assert.equal(part('prompt').selectionEnd, 4);
    assert.deepEqual(shown(), ['idle', HINT, '']);
    assert.ok(!part('mic').disabled && !ports[0].open);
    assert.equal(ports.length, 1, 'the comment waits for Enter');
});

test('Enter ends the recording and sends the comment after the last text', async () => {
    let {part, ports, key, shown, type} = await comment();
    part('mic').fire('click');
    key('Enter');
    key('Enter');
    assert.deepEqual(plain(ports[0].sent), STOP);
    assert.equal(ports.length, 1);
    ports[0].answer({text: 'Make it red'});
    ports[0].answer({done: true});
    assert.equal(ports[1].name, 'clanker-office-design-send');
    assert.equal(ports[1].sent[0].prompt, 'Make it red');
    assert.ok(part('mic').disabled);
    part('mic').fire('click');
    assert.equal(ports.length, 2, 'no recording while the comment is on its way');
    ports[1].answer({status: 'failed', error: 'Lost.'});
    assert.ok(!part('mic').disabled);

    // Enter also counts after the button stopped the recording.
    ({part, ports, key, shown, type} = await comment());
    part('mic').fire('click');
    part('mic').fire('click');
    key('Enter');
    ports[0].answer({done: true});
    assert.deepEqual(shown(), ['idle', 'No speech was heard.', 'error']);
    assert.equal(ports.length, 1, 'there is no empty ticket');
    type('Typed');
    part('mic').fire('click');
    key('Enter');
    ports[1].answer({done: true});
    assert.equal(ports[2].sent[0].prompt, 'Typed');
});

test('an error of the microphone keeps the comment', async () => {
    const {part, type, ports, key, shown} = await comment();
    type('Typed');
    part('mic').fire('click');
    key('Enter');
    ports[0].answer({text: 'and spoken'});
    ports[0].answer({error: 'No microphone.'});
    assert.deepEqual(shown(), ['idle', 'No microphone.', 'error']);
    assert.equal(part('prompt').value, 'Typed and spoken');
    assert.equal(ports.length, 1, 'the comment is not sent');
    part('mic').fire('click');
    ports[1].lose();
    assert.deepEqual(shown(), ['idle', 'Lost the connection. Check that the Office is running and try again.', 'error']);
});

test('the recording ends with its comment', async () => {
    const ends = {
        escape: ({key}) => key('Escape'),
        pause: ({context}) => tell([context], message(OFFICE, 'pause')),
        stop: ({context}) => tell([context], message(OFFICE, 'deactivate')),
        leave: ({page}) => page.fire('pagehide', page.document),
    };
    for (const [name, end] of Object.entries(ends)) {
        const view = await comment();
        view.part('mic').fire('click');
        end(view);
        assert.ok(!view.ports[0].open, name);
        view.ports[0].answer({text: 'late'});
        assert.equal(view.part('prompt').value, '', name);
        assert.equal(view.part('mic').className, 'idle', name);
    }
});

// The voice port of a page, and the native ports that the background script opened for it.
async function voice(pinned = true) {
    const storage = new Map(), natives = [];
    const office = background(OFFICE, storage, []);
    if (pinned) await office(message(OFFICE, 'pin', {tabId: 7, floor: {id: 1, path: '/work/shop', name: 'shop'}}));
    const port = () => {
        const it = {sent: [], open: true, disconnect() { it.open = false; }, postMessage: sent => it.sent.push(plain(sent)),
            onMessage: {addListener: listener => { it.receive = listener; }}, onDisconnect: {addListener: listener => { it.close = listener; }}};
        return it;
    };
    office.context.chrome.runtime.connectNative = () => {
        natives.push(port());
        return natives.at(-1);
    };
    const page = Object.assign(port(), {name: 'clanker-office-design-voice', sender: {tab: {id: 7}}});
    office.context.events.connect(page);
    return {page, natives, wait: () => new Promise(resolve => setImmediate(resolve))};
}

test('the background script connects the page with the microphone of the Office', async () => {
    let {page, natives, wait} = await voice();
    // The user is faster than the connection.
    page.receive({type: 'voice.stop'});
    await wait();
    assert.deepEqual(natives[0].sent, [{type: 'voice.start'}, {type: 'voice.stop'}]);
    natives[0].receive({type: 'voice', text: 'Hello'});
    natives[0].receive({type: 'voice'});
    assert.deepEqual(page.sent, [{text: 'Hello'}, {done: true}]);
    assert.ok(!natives[0].open && !page.open);

    ({page, natives, wait} = await voice());
    await wait();
    page.receive({type: 'browser.send'});
    assert.deepEqual(natives[0].sent, [{type: 'voice.start'}]);
    page.close();
    assert.ok(!natives[0].open, 'the closed page cancels the recording');

    for (const [frame, error] of [[{type: 'voice', error: 'No microphone.'}, 'No microphone.'], [{type: 'error', error: 'Not running.'}, 'Not running.']]) {
        ({page, natives, wait} = await voice());
        await wait();
        natives[0].receive(frame);
        assert.deepEqual(page.sent, [{error}]);
        assert.ok(!natives[0].open);
    }
    ({page, natives, wait} = await voice());
    await wait();
    natives[0].close({error: {message: 'No such native application'}});
    assert.match(page.sent[0].error, /not registered/);

    ({page, natives, wait} = await voice());
    page.close();
    await wait();
    assert.equal(natives.length, 0, 'the page closed before the start');
    ({page, natives, wait} = await voice(false));
    await wait();
    assert.deepEqual([page.sent, natives.length], [[{error: 'Choose an office for this tab first.'}], 0]);
});

test('a comment has the text and the HTML of its element', async () => {
    const send = async (element, selection = null) => {
        const page = new Page();
        page.selection = selection;
        const context = load(world(page), OFFICE, CONTENT);
        context.getComputedStyle = node => ({display: node.localName === 'b' ? 'inline' : 'block'});
        tell([context], message(OFFICE, 'activate', {office: 'shop'}));
        page.fire('click', element);
        await new Promise(resolve => setImmediate(resolve));
        const part = id => page.hosts[0].parts.getElementById(id);
        part('prompt').value = 'Make it red';
        part('prompt').fire('keydown', {key: 'Enter'});
        return {target: JSON.parse(JSON.stringify(context.ports[0].sent[0].target)), shown: part('target').textContent};
    };
    const button = Object.assign(new Element('button'), {innerText: ' Buy\n now '});
    let {target, shown} = await send(button);
    assert.deepEqual(target, {selector: 'button', text: 'Buy now', html: '<button></button>', html_length: 17});
    assert.equal(shown, 'button');
    ({target} = await send(new Element('img')));
    assert.equal(target.text, '');

    // The limit is in the middle of a character of two units.
    const long = Object.assign(new Element('p'), {outerHTML: 'a'.repeat(19999) + '\u{1f600}'.repeat(5)});
    ({target} = await send(long));
    assert.deepEqual([target.html, target.html_length], ['a'.repeat(19999), 20009]);

    const inline = Object.assign(new Element('b'), {parentElement: Object.assign(new Element('p'), {outerHTML: '<p>a <b>c</b></p>', children: []})});
    const range = {commonAncestorContainer: {nodeType: 3, parentElement: inline}, getBoundingClientRect: () => ({left: 0, top: 0, bottom: 9})};
    ({target, shown} = await send(inline, {rangeCount: 1, isCollapsed: false, toString: () => ' c ', getRangeAt: () => range, removeAllRanges() {}}));
    assert.deepEqual(target, {selector: 'p', text: 'c', html: '<p>a <b>c</b></p>', html_length: 17});
    assert.equal(shown, '"c"');
});

test('the popup lists the open offices', async () => {
    const floors = [{id: 1, path: '/work/shop', name: 'shop'}, {id: 2, path: '/work/blog', name: 'blog'}];
    const open = async (floors, pinned) => {
        const document = {...parts(), createElement: name => new Element(name)}, asked = [];
        const values = {'clanker-office-design-pinned': pinned, 'clanker-office-design-floors': floors};
        const context = vm.createContext({document, window: {close() { asked.push('closed'); }}, chrome: {
            tabs: {query: async () => [{id: 7}]},
            runtime: {sendMessage: async sent => { asked.push(sent); return {ok: true, value: values[sent.type]}; }},
        }});
        load(context, OFFICE, ['protocol.js', 'popup.js']);
        await new Promise(resolve => setImmediate(resolve));
        const part = id => document.getElementById(id);
        return {part, asked, buttons: part('floors').children};
    };
    let popup = await open(floors, null);
    assert.deepEqual(popup.buttons.map(button => button.children.map(child => child.textContent)),
        [['shop', '/work/shop'], ['blog', '/work/blog']]);
    assert.ok(popup.part('status').hidden && popup.part('pin').hidden);
    popup.buttons[1].fire('click');
    await new Promise(resolve => setImmediate(resolve));
    assert.deepEqual(JSON.parse(JSON.stringify(popup.asked.slice(2))),
        [{type: 'clanker-office-design-pin', tabId: 7, floor: floors[1]}, 'closed']);

    popup = await open(floors, {floor: floors[0], paused: false});
    assert.equal(popup.part('pinned').textContent, 'Sending to shop');
    assert.deepEqual(popup.buttons.map(button => button.classList.contains('pinned')), [true, false]);
    popup = await open(floors.slice(1), {floor: floors[0], paused: true});
    assert.equal(popup.part('status').textContent, 'shop is not open. Choose an office for this tab.');
    popup = await open([], null);
    assert.equal(popup.part('status').textContent, 'No office is open.');
});

// A tab with the Prompt Builder. The Office answers a draft after its last file.
async function building() {
    const sent = [], shots = new Map(), storage = new Map(), told = [], view = {reply: {status: 'created', ticket: 12, office: 'shop'}};
    let missing = 0;
    const office = background(OFFICE, storage, [], frame => {
        sent.push(plain(frame));
        missing = frame.type === 'browser.batch' ? frame.files.length : missing - 1;
        return missing ? null : {type: 'status', nonce: frame.nonce, ...view.reply};
    }, [], shots, told);
    const ask = async (action, more = {}) => plain(await office(message(OFFICE, action, {tabId: 7, ...more})));
    await ask('pin', {floor: {id: 2, path: '/work/shop', name: 'shop'}});
    await ask('mode', {builder: true});
    // A message of the page.
    const page = (action, more = {}) => new Promise(resolve => office.context.events.message(message(OFFICE, action, more),
        {tab: {id: 7}, url: 'https://example.com/'}, answer => resolve(plain(answer))));
    const add = (id, more = {}) => page('draft-add', {element: {id, title: 'Shop', image: 'data:image/png;base64,' + id,
        target: {selector: 'a', text: 'Buy', html: '<a>Buy</a>', html_length: 10}, ...more}});
    const ids = async () => (await page('draft-read')).value.elements.map(({id}) => id);
    return Object.assign(view, {office, sent, shots, storage, told, ask, page, add, ids});
}

test('a draft collects elements and becomes one ticket', async () => {
    const {ask, page, add, sent, shots, storage, told, ids} = await building();
    assert.deepEqual((await add('a')).value, {dropped: false});
    await add('b', {image: null, title: ''});
    await add('c');
    await add('d');
    await page('draft-prompt', {prompt: ' Fix [Element #1]\nand more '});
    assert.deepEqual(sent, [], 'nothing goes to the Office yet');
    await page('draft-remove', {id: 'c'});
    assert.deepEqual(await ids(), ['a', 'b', 'd']);
    assert.deepEqual([...shots.keys()], ['a', 'd']);
    // A new page needs a new pin. The mode and the draft stay.
    await ask('resume');
    assert.equal((await ask('pinned')).value.builder, true);
    assert.equal(told.at(-1).builder, true);
    assert.deepEqual((await page('draft-send', {title: 'Shop'})).value, {ticket: 12, office: 'shop'});
    const [batch, ...files] = sent;
    const {nonce} = batch;
    const target = {selector: 'a', text: 'Buy', html: '<a>Buy</a>', html_length: 10}, url = 'https://example.com/';
    assert.match(nonce, /^[0-9a-f-]{36}$/);
    assert.deepEqual(batch, {type: 'browser.batch', nonce, floor: 2, path: '/work/shop', prompt: 'Fix [Element #1]\nand more', url, page_title: 'Shop', items: [
        {url, title: 'Shop', target, screenshot: 'screenshot-1.png'},
        {url, target},
        {url, title: 'Shop', target, screenshot: 'screenshot-3.png'},
    ], files: ['screenshot-1.png', 'screenshot-3.png']});
    assert.deepEqual(files, [{type: 'ticket.file', nonce, name: 'screenshot-1.png', data: 'a'}, {type: 'ticket.file', nonce, name: 'screenshot-3.png', data: 'd'}]);
    assert.deepEqual([await ids(), shots.size, storage.size], [[], 0, 1]);
});

test('a draft that did not arrive stays, and its retry is the same draft', async () => {
    const view = await building();
    const {page, add, sent, ids, shots} = view;
    const send = () => page('draft-send', {title: 'Shop'});
    view.reply = {status: 'failed', error: 'Lost.'};
    await add('a');
    await page('draft-prompt', {prompt: 'One'});
    assert.equal((await send()).error, 'Lost.');
    assert.deepEqual([await ids(), shots.size], [['a'], 1]);
    await page('draft-prompt', {prompt: 'One'});
    await send();
    // The Office can have the ticket of a lost answer. With the old nonce it would ignore the new text.
    await page('draft-prompt', {prompt: 'Two'});
    await send();
    const nonces = sent.filter(({type}) => type === 'browser.batch').map(({nonce}) => nonce);
    assert.equal(nonces[1], nonces[0]);
    assert.notEqual(nonces[2], nonces[0]);
    await page('draft-prompt', {prompt: 'a\u0007'});
    assert.match((await send()).error, /control character/);
    assert.equal(sent.filter(({type}) => type === 'browser.batch').length, 3);
});

test('a draft has at most 8 screenshots and 50 elements', async () => {
    const {page, add, shots, ids} = await building();
    for (let i = 0; i < 8; ++i) assert.ok(!(await add(`s${i}`)).value.dropped);
    assert.ok((await add('ninth')).value.dropped);
    await page('draft-remove', {id: 's0'});
    assert.ok(!(await add('tenth')).value.dropped, 'there is a place again');
    assert.equal(shots.size, 8);
    assert.match((await add('long', {target: {selector: 'a'.repeat(1025)}})).error, /too long/);
    for (let i = 9; i < 50; ++i) await add(`t${i}`, {image: null});
    assert.match((await add('more')).error, /at most 50/);
    assert.equal((await ids()).length, 50);
});

test('the draft ends with Clear, Stop, and its tab', async () => {
    for (const end of ['clear', 'unpin', 'removed']) {
        const {office, ask, page, add, shots, storage} = await building();
        await add('a');
        if (end === 'removed') office.context.events.removed(7);
        else if (end === 'clear') await page('draft-clear');
        else await ask(end);
        await new Promise(resolve => setImmediate(resolve));
        assert.equal(shots.size, 0, end);
        assert.ok(!storage.has('clanker-office-design-draft:7'), end);
    }
    const {office, shots} = await building();
    shots.set('old', 'data');
    await office.context.events.startup();
    assert.equal(shots.size, 0, 'screenshots of the last session');
});

// A page with the Prompt Builder. `answers` has the results of the background script.
async function builder(saved = {prompt: '', elements: []}) {
    const page = new Page(), asked = [], clock = {now: 0};
    const context = world(page);
    const answers = {'draft-read': {value: saved}, 'draft-add': {value: {dropped: false}}, 'draft-send': {value: {ticket: 12, office: 'shop'}}};
    context.Date = {now: () => clock.now};
    context.chrome.runtime.sendMessage = async sent => {
        const action = sent.type.replace('clanker-office-design-', '');
        if (action.startsWith('draft-')) asked.push([action, plain(sent)]);
        const {error, value = null} = answers[action] ?? {};
        return error ? {ok: false, error} : {ok: true, value};
    };
    load(context, OFFICE, CONTENT);
    tell([context], message(OFFICE, 'activate', {office: 'shop', builder: true}));
    const wait = () => new Promise(resolve => setImmediate(resolve));
    await wait();
    const [host] = page.hosts;
    const part = id => host.parts.getElementById(id);
    const field = part('text');
    return {page, context, part, field, asked, answers, clock, wait, ports: context.ports,
        click: async name => { page.fire('click', new Element(name)); await wait(); },
        type: text => { Object.assign(field, {value: text, selectionStart: text.length, selectionEnd: text.length}); field.fire('input'); },
        escape: () => { for (const [name, listener] of page.listeners) if (name === 'keydown') listener({key: 'Escape', isTrusted: true, preventDefault() {}, stopImmediatePropagation() {}}); },
        chips: () => part('elements').children.map(chip => chip.children[0].textContent),
        last: action => asked.filter(([name]) => name === action).at(-1)?.[1]};
}

test('a click puts the marker of its element into the prompt', async () => {
    const {part, field, click, type, escape, chips, last, answers, ports} = await builder();
    assert.equal(part('builder').style.display, 'block');
    type('Make red');
    // The marker comes to the caret.
    Object.assign(field, {selectionStart: 4, selectionEnd: 4});
    await click('button');
    assert.equal(field.value, 'Make [Element #1] red');
    assert.equal(last('draft-prompt').prompt, field.value);
    assert.deepEqual(last('draft-add').element.target.selector, 'button');
    type(field.value + ', and');
    await click('p');
    await click('img');
    assert.equal(field.value, 'Make [Element #1] red, and [Element #2] [Element #3] ');
    assert.deepEqual(chips(), ['#1 button', '#2 p', '#3 img']);
    // The numbers after a removed element change, as in the ticket.
    part('elements').children[0].children[1].fire('click');
    assert.equal(field.value, 'Make red, and [Element #1] [Element #2] ');
    assert.deepEqual(chips(), ['#1 p', '#2 img']);
    escape();
    assert.equal(field.value, 'Make red, and [Element #1] ');
    escape();
    assert.deepEqual(chips(), ['#1 p'], 'Esc removes only the last click');
    await click('b');
    type(field.value + 'big');
    escape();
    assert.equal(chips().length, 2, 'the user went on');
    answers['draft-add'] = {value: {dropped: true}};
    await click('i');
    assert.equal(part('result').textContent, '[Element #3] has no screenshot. A ticket has at most 8.');
    answers['draft-add'] = {error: 'Too many.'};
    await click('u');
    assert.deepEqual([chips().length, part('result').textContent], [3, 'Too many.']);
    assert.ok(!field.value.includes('#4'));
    assert.equal(ports.length, 0);
});

test('spoken text comes before the first marker that the user clicked while saying it', async () => {
    // The user talks at 15 characters each second. A text comes 1 second after its last word.
    const words = seconds => 'word '.repeat(seconds * 3).trim();
    const after = async (clicks, texts) => {
        const {part, field, click, clock, ports} = await builder();
        part('speak').fire('click');
        const steps = [...clicks.map(at => [at, null]), ...texts].sort(([a], [b]) => a - b);
        for (const [at, text] of steps) {
            clock.now = at * 1000;
            if (text === null) await click('p');
            else ports[0].answer({text});
        }
        return field.value.replace(/(word ?)+/g, found => `${found.trim().split(' ').length} `).trim();
    };
    // Six seconds without a pause, a click, and three more seconds.
    assert.equal(await after([6], [[10, words(9)]]), '27 [Element #1]');
    // The longest part has 12 seconds. The next part belongs to the text after the click.
    assert.equal(await after([11], [[13, words(12)], [25, words(12)]]), '36 [Element #1] 36');
    // The last words are still on their way.
    assert.equal(await after([3], [[4, words(2)]]), '6 [Element #1]');
    // The first words come after the click, directly after the start and after a long silence.
    assert.equal(await after([1], [[7, words(4)]]), '[Element #1] 12');
    assert.equal(await after([40], [[4, words(2)], [54, words(12)]]), '6 [Element #1] 36');
    // The text is there, then the user clicks and goes on.
    assert.equal(await after([5], [[4, words(2)], [9, words(2)]]), '6 [Element #1] 6');
    // One click before the words, and one during them.
    assert.equal(await after([1, 5], [[8, words(4)]]), '[Element #1] 12 [Element #2]');
    // Two clicks during the same words.
    assert.equal(await after([4, 5], [[8, words(5)]]), '15 [Element #1] [Element #2]');
});

test('words that the user says directly after a click come after its marker', async () => {
    // The click is at 3 seconds. The recording ends with a pause as in voice.rs, or with the button.
    const place = async (rate, start, seconds, transcription, stops) => {
        const {part, field, click, clock, ports} = await builder();
        part('speak').fire('click');
        clock.now = 3000;
        await click('p');
        clock.now += (start + seconds) * 1000;
        if (stops) {
            clock.now += 300;
            part('speak').fire('click');
        } else clock.now += seconds < 1.5 ? 1000 : 400;
        clock.now += transcription * 1000;
        ports[0].answer({text: 'a'.repeat(Math.round(rate * seconds))});
        return field.value.startsWith('[Element #1]');
    };
    for (const rate of [12, 15, 18])
        for (const start of [0, 0.3, 1])
            for (const seconds of [1, 3, 8])
                for (const transcription of [0.3, 0.6, 1])
                    for (const stops of [false, true])
                        assert.ok(await place(rate, start, seconds, transcription, stops), JSON.stringify({rate, start, seconds, transcription, stops}));
    // The click was during the words, and then the user stopped.
    for (const stops of [false, true]) assert.ok(!(await place(15, -4, 6, 0.6, stops)));
});

test('the microphone goes on while the user clicks', async () => {
    const {part, field, click, clock, ports, wait, asked, last} = await builder();
    const say = (now, text) => { clock.now = now; ports[0].answer({text}); };
    clock.now = 100000;
    part('speak').fire('click');
    await click('a');
    say(103000, 'should be red.');
    assert.equal(field.value, '[Element #1] should be red.', 'the user clicked before the first word');
    // The user speaks during the click. The next text is from before it.
    clock.now = 104000;
    await click('b');
    say(106000, 'Then this one');
    say(109000, 'is too big.');
    assert.equal(field.value, '[Element #1] should be red. Then this one [Element #2] is too big.');
    // After a silence, the text is about the new element.
    clock.now = 130000;
    await click('i');
    say(133000, 'is good.');
    assert.match(field.value, /too big\. \[Element #3\] is good\.$/);
    assert.equal(last('draft-prompt').prompt, field.value);
    assert.ok(ports[0].open);
    // Send waits for the last words.
    part('text').fire('keydown', {key: 'Enter'});
    assert.deepEqual(plain(ports[0].sent), STOP);
    assert.equal(last('draft-send'), undefined);
    ports[0].answer({text: 'Thanks.'});
    ports[0].answer({done: true});
    await wait();
    assert.match(asked.filter(([name]) => name === 'draft-prompt').at(-1)[1].prompt, /Thanks\.$/);
    assert.deepEqual(last('draft-send').title, 'Shop');
    assert.deepEqual([field.value, part('elements').children.length, part('result').textContent], ['', 0, 'Ticket #12 created in shop']);
});

test('the Prompt Builder keeps its draft', async () => {
    const view = await builder({prompt: 'Fix [Element #1] ', elements: [{id: 'a', selector: '#pro', text: ''}]});
    const {context, part, field, click, chips, answers, wait, last, ports} = view;
    assert.deepEqual([field.value, chips()], ['Fix [Element #1] ', ['#1 #pro']]);
    await click('p');
    assert.equal(field.value, 'Fix [Element #1] [Element #2] ');
    answers['draft-send'] = {error: 'Lost.'};
    part('send').fire('click', {isTrusted: false});
    assert.equal(last('draft-send'), undefined, 'a script does not send');
    part('send').fire('click');
    assert.ok(field.disabled);
    await wait();
    assert.deepEqual([part('result').textContent, field.disabled, chips().length], ['Not sent to shop: Lost.', false, 2]);
    part('speak').fire('click');
    tell([context], message(OFFICE, 'mode', {builder: false}));
    assert.deepEqual([part('builder').style.display, ports[0].open], ['none', false]);
    await click('p');
    assert.equal(part('composer').style.display, 'block', 'the box for one comment');
    tell([context], message(OFFICE, 'mode', {builder: true}));
    assert.equal(part('builder').style.display, 'none');
    part('prompt').fire('keydown', {key: 'Escape'});
    assert.equal(part('builder').style.display, 'block');
    await wait();
    part('clear').fire('click');
    assert.deepEqual([field.value, chips().length, last('draft-clear').type], ['', 0, 'clanker-office-design-draft-clear']);
    part('send').fire('click');
    assert.equal(part('result').textContent, 'Type feedback first.');
    tell([context], message(OFFICE, 'pause'));
    assert.equal(part('builder').style.display, 'none');
});

// A page can do this only for its own tab.
test('the palette controls its own tab', async () => {
    const storage = new Map(), badge = [], told = [];
    const office = background(OFFICE, storage, [], undefined, badge, new Map(), told);
    const floor = {id: 1, path: '/work/shop', name: 'shop'};
    for (const tabId of [7, 8]) await office(message(OFFICE, 'pin', {tabId, floor}));
    const other = plain(storage.get('clanker-office-design-pin:8'));
    const page = (action, more = {}) => new Promise(resolve => office.context.events.message(message(OFFICE, action, {tabId: 8, ...more}),
        {tab: {id: 7}, url: 'https://example.com/'}, answer => resolve(plain(answer))));
    const mine = async () => plain((await office(message(OFFICE, 'pinned', {tabId: 7}))).value);
    assert.ok((await page('pause')).ok);
    assert.deepEqual([(await mine()).paused, badge.at(-1), told.at(-1).type], [true, '||', 'clanker-office-design-pause']);
    await page('mode', {builder: true});
    await page('place', {x: 30, y: 40});
    assert.deepEqual(await mine(), {floor, paused: true, builder: true, place: {x: 30, y: 40}});
    assert.ok((await page('resume')).ok);
    assert.equal(badge.at(-1), 'ON');
    assert.deepEqual(told.at(-1), {type: 'clanker-office-design-activate', office: 'shop', paused: false, builder: true, place: {x: 30, y: 40}});
    // The palette comes back on a new page, also when it is paused.
    await page('pause');
    const count = told.length, updated = async change => {
        office.context.events.updated(7, change);
        await new Promise(resolve => setImmediate(resolve));
    };
    await updated({status: 'complete'});
    assert.equal(told.length, count, 'the page is not new');
    badge.push('');
    await updated({status: 'loading'});
    assert.equal(told.length, count);
    await updated({status: 'complete'});
    assert.deepEqual([told.at(-1).type, told.at(-1).paused, badge.at(-1)], ['clanker-office-design-activate', true, '||']);
    assert.ok((await page('unpin')).ok);
    assert.deepEqual([await mine(), badge.at(-1)], [null, '']);
    // The Back button can show an old page, and its palette is still active.
    const stopped = told.length;
    await updated({status: 'loading'});
    assert.equal(told.length, stopped);
    await updated({status: 'complete'});
    assert.deepEqual(told.slice(stopped), [{type: 'clanker-office-design-deactivate'}]);
    office.context.chrome.tabs.sendMessage = async () => { throw new Error('No script in the page.'); };
    await updated({status: 'complete'});
    assert.ok((await office(message(OFFICE, 'pinned', {tabId: 7}))).ok, 'a page without the script is no error');
    assert.equal((await page('pause')).error, 'Choose an office for this tab first.');
    for (const action of ['pin', 'pinned', 'floors']) assert.equal((await page(action, {floor})).error, 'Unsupported request.', action);
    assert.deepEqual(plain(storage.get('clanker-office-design-pin:8')), other, 'the other tab did not change');
});

test('the palette stays on the page and shows its state', async () => {
    const {page, context, part, click} = await builder();
    const asked = [];
    context.chrome.runtime.sendMessage = async sent => { asked.push(plain(sent)); return {ok: true, value: {prompt: '', elements: []}}; };
    const shown = () => [part('office').textContent, part('toggle').textContent, part('single')['aria-pressed'], part('builder').style.display];
    assert.deepEqual(shown(), ['shop', 'Pause', 'false', 'block']);
    tell([context], message(OFFICE, 'mode', {builder: false}));
    assert.deepEqual(shown(), ['shop', 'Pause', 'true', 'none']);
    tell([context], message(OFFICE, 'pause'));
    assert.deepEqual(shown(), ['Paused: shop', 'Resume', 'true', 'none']);
    assert.deepEqual(page.names(), [OFFICE.element]);
    assert.ok(!page.fire('click', new Element()).prevented, 'the page has its clicks');
    asked.length = 0;
    part('stop').fire('click', {isTrusted: false});
    assert.deepEqual(asked, [], 'a script does not stop the review');
    for (const id of ['toggle', 'build', 'single', 'stop']) part(id).fire('click');
    assert.deepEqual(asked.map(({type, builder}) => [type.replace('clanker-office-design-', ''), builder]),
        [['resume', undefined], ['mode', true], ['mode', false], ['unpin', undefined]]);
    tell([context], message(OFFICE, 'activate', {office: 'blog', paused: true, builder: false}));
    assert.deepEqual(shown(), ['Paused: blog', 'Resume', 'true', 'none']);
    await click('p');
    assert.notEqual(part('composer').style.display, 'block');
    tell([context], message(OFFICE, 'deactivate'));
    assert.deepEqual([page.names(), page.listeners.length], [[], 0]);
});

test('the page does not get the pointer events of the palette', async () => {
    const {page} = await builder();
    for (const type of ['pointerdown', 'pointermove', 'pointerup', 'mousedown', 'mousemove', 'mouseup', 'click', 'dblclick', 'contextmenu']) {
        let stopped = false;
        page.hosts[0].fire(type, {stopPropagation: () => { stopped = true; }});
        assert.ok(stopped, type);
    }
});

test('the user moves the palette inside the window', async () => {
    const {context, part} = await builder();
    const palette = part('palette'), bar = part('bar'), places = [];
    context.chrome.runtime.sendMessage = async sent => { places.push(plain(sent)); return {ok: true, value: {prompt: '', elements: []}}; };
    Object.assign(palette, {offsetWidth: 420, offsetHeight: 200, getBoundingClientRect() {
        const left = parseFloat(this.style.left), top = parseFloat(this.style.top);
        return {left, top, right: left + 420, bottom: top + 200};
    }});
    const at = () => [palette.style.left, palette.style.top];
    context.resized();
    assert.deepEqual(at(), ['364px', '384px'], 'at the bottom right of 800 x 600');
    const pointer = (type, clientX, clientY, more = {}) => bar.fire(type, {clientX, clientY, button: 0, pointerId: 1, target: bar, ...more});
    pointer('pointermove', 0, 0);
    pointer('pointerdown', 374, 394, {target: {closest: () => part('stop')}});
    pointer('pointermove', 0, 0);
    pointer('pointerdown', 374, 394);
    pointer('lostpointercapture', 374, 394);
    assert.deepEqual([at(), places], [['364px', '384px'], []], 'a click on the bar moves nothing');
    pointer('pointerdown', 374, 394);
    pointer('pointermove', 110, 60);
    assert.deepEqual(at(), ['100px', '50px']);
    pointer('pointermove', -500, 900);
    assert.deepEqual(at(), ['0px', '400px']);
    pointer('lostpointercapture', -500, 900);
    assert.deepEqual(places, [{type: 'clanker-office-design-place', x: 0, y: 400}]);
    pointer('pointermove', 300, 300);
    assert.deepEqual(at(), ['0px', '400px'], 'the user let go');
    // A smaller window moves the palette, and a larger one moves it back.
    context.innerHeight = 300;
    context.resized();
    assert.deepEqual(at(), ['0px', '100px']);
    context.innerHeight = 600;
    tell([context], message(OFFICE, 'pause'));
    assert.deepEqual(at(), ['0px', '400px']);
    tell([context], message(OFFICE, 'activate', {office: 'shop', builder: true, place: {x: 20, y: 30}}));
    assert.deepEqual(at(), ['20px', '30px'], 'the place of the last page');
});

test('the box for one comment has buttons', async () => {
    const {part, type, ports} = await comment();
    part('submit').fire('click');
    assert.equal(part('status').textContent, 'Type feedback first.');
    type('Make it red');
    part('submit').fire('click', {isTrusted: false});
    assert.equal(ports.length, 0, 'a script does not send');
    part('submit').fire('click');
    assert.equal(ports[0].sent[0].prompt, 'Make it red');
    assert.ok(part('submit').disabled && part('cancel').disabled);
    part('cancel').fire('click');
    assert.equal(part('composer').style.display, 'block', 'the comment is on its way');
    ports[0].answer({status: 'failed', error: 'Lost.'});
    assert.ok(!part('submit').disabled);
    part('cancel').fire('click');
    assert.equal(part('composer').style.display, 'none');
});

test('the popup changes the mode', async () => {
    const floor = {id: 1, path: '/work/shop', name: 'shop'}, asked = [];
    const document = {...parts(), createElement: name => new Element(name)};
    const context = vm.createContext({document, window: {close() { asked.push('closed'); }}, chrome: {
        tabs: {query: async () => [{id: 7}]},
        runtime: {sendMessage: async sent => {
            asked.push(plain(sent));
            return {ok: true, value: sent.type.endsWith('pinned') ? {floor, paused: false, builder: false} : [floor]};
        }},
    }});
    load(context, OFFICE, ['protocol.js', 'popup.js']);
    await new Promise(resolve => setImmediate(resolve));
    const part = id => document.getElementById(id);
    assert.deepEqual([part('single')['aria-pressed'], part('builder')['aria-pressed'], part('mode').hidden], ['true', 'false', false]);
    await part('builder').onclick();
    assert.deepEqual(asked.slice(-2), [{...message(OFFICE, 'mode'), tabId: 7, builder: true}, 'closed']);
});

test('both manifests have the same version and texts', () => {
    const [chromium, firefox] = ['chromium', 'firefox'].map(browser =>
        JSON.parse(readFileSync(`${OFFICE.folder}/manifest.${browser}.json`, 'utf8')));
    for (const field of ['name', 'version', 'description', 'permissions', 'action'])
        assert.deepEqual(chromium[field], firefox[field], field);
    assert.equal(chromium.name, 'Clanker Office Design');
    assert.equal(firefox.browser_specific_settings.gecko.id, 'clanker-office-design@clanker');
});
