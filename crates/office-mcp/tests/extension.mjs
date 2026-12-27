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
            children: [], textContent: '', outerHTML: `<${localName}></${localName}>`, classList: {add: name => classes.add(name), contains: name => classes.has(name)}});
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
    }
    getBoundingClientRect() { return {x: 10, y: 10, left: 10, top: 10, right: 60, bottom: 30, width: 50, height: 20}; }
    focus() {}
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

// A background script with storage that both extensions share. `answer` makes the frame of the native host.
function background(extension, storage, native, answer = () => ({type: 'floors', floors: []}), badge = []) {
    const events = {};
    const event = name => ({addListener: listener => { events[name] = listener; }});
    const context = vm.createContext({events});
    context.importScripts = file => load(context, extension, [file]);
    context.chrome = {
        storage: {session: {
            get: async key => ({[key]: storage.get(key)}),
            set: async values => { for (const [key, value] of Object.entries(values)) storage.set(key, value); },
            remove: async key => storage.delete(key),
        }},
        action: {setBadgeBackgroundColor: async () => {}, setBadgeText: async ({text}) => { badge.push(text); }, getBadgeText: async () => 'ON'},
        scripting: {executeScript: async () => {}},
        tabs: {sendMessage: async () => {}, onRemoved: event('removed')},
        runtime: {
            getURL: () => 'chrome-extension://own/', onMessage: event('message'), onConnect: event('connect'),
            connectNative: host => {
                native.push(host);
                let listener;
                return {onMessage: {addListener: added => { listener = added; }}, onDisconnect: {addListener() {}},
                    postMessage: sent => queueMicrotask(() => listener(answer(sent))), disconnect() {}};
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
    assert.deepEqual(JSON.parse(JSON.stringify(sent)), [{type: 'send', nonce: 'n1', floor: 2, path: '/work/shop',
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
        shown: () => [part('mic').className, part('status').textContent, part('status').className]};
}

const HINT = 'Enter sends. Shift+Enter adds a line. Esc cancels.';
const STOP = [{type: 'voice_stop'}];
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
    page.receive({type: 'voice_stop'});
    await wait();
    assert.deepEqual(natives[0].sent, [{type: 'voice'}, {type: 'voice_stop'}]);
    natives[0].receive({type: 'voice', text: 'Hello'});
    natives[0].receive({type: 'voice'});
    assert.deepEqual(page.sent, [{text: 'Hello'}, {done: true}]);
    assert.ok(!natives[0].open && !page.open);

    ({page, natives, wait} = await voice());
    await wait();
    page.receive({type: 'send'});
    assert.deepEqual(natives[0].sent, [{type: 'voice'}]);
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

test('both manifests have the same version and texts', () => {
    const [chromium, firefox] = ['chromium', 'firefox'].map(browser =>
        JSON.parse(readFileSync(`${OFFICE.folder}/manifest.${browser}.json`, 'utf8')));
    for (const field of ['name', 'version', 'description', 'permissions', 'action'])
        assert.deepEqual(chromium[field], firefox[field], field);
    assert.equal(chromium.name, 'Clanker Office Design');
    assert.equal(firefox.browser_specific_settings.gecko.id, 'clanker-office-design@clanker');
});
