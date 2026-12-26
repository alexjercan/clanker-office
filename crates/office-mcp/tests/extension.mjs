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
            const port = {name, sent: [], onDisconnect: {addListener() {}}, disconnect() {},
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
    assert.notEqual(mine.SEND_PORT, old.SEND_PORT);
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
