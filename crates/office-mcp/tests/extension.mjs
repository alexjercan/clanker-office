// The scripts of the extension in one page with the old Clanker Review extension, without a browser.
// The page, the events and the browser API are small fakes. `extension.rs` starts this file.
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import test from 'node:test';
import vm from 'node:vm';

const folder = import.meta.dirname;
const OFFICE = {name: 'office', folder: `${folder}/../../../extension`, element: 'clanker-office-design'};
const CLANKER = {name: 'clanker', folder: `${folder}/fixtures/clanker-review`, element: 'clanker-review'};

class Element {
    constructor(localName = 'div') {
        Object.assign(this, {localName, nodeType: 1, style: {}, listeners: [], parentElement: null, value: '', id: ''});
    }
    attachShadow() {
        const parts = new Map();
        return {getElementById: id => parts.get(id) ?? parts.set(id, new Element()).get(id)};
    }
    addEventListener(type, listener) { this.listeners.push([type, listener]); }
    getAttribute() { return null; }
    getBoundingClientRect() { return {x: 10, y: 10, left: 10, top: 10, right: 60, bottom: 30, width: 50, height: 20}; }
    focus() {}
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
            const port = {name, sent: [], onMessage: {addListener() {}}, onDisconnect: {addListener() {}}};
            port.postMessage = message => port.sent.push(message);
            context.ports.push(port);
            return port;
        },
    }};
    return vm.createContext(Object.assign(context, {
        Element, crypto, document: page.document, Node: {ELEMENT_NODE: 1}, CSS: {escape: text => text},
        innerWidth: 800, innerHeight: 600, scrollX: 0, scrollY: 0, setTimeout: () => 0, clearTimeout: () => {},
        getSelection: () => null, requestAnimationFrame: run => queueMicrotask(run),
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
        tell(contexts, message(OFFICE, 'activate', {agent: 'Ada'}));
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
        tell(contexts, message(OFFICE, 'activate', {agent: 'Ada'}));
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
    tell([context], message(OFFICE, 'activate', {agent: 'Ada'}));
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

// A background script with storage that both extensions share.
function background(extension, storage, native) {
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
        action: {setBadgeBackgroundColor: async () => {}, setBadgeText: async () => {}, getBadgeText: async () => 'ON'},
        scripting: {executeScript: async () => {}},
        tabs: {sendMessage: async () => {}, onRemoved: event('removed')},
        runtime: {
            getURL: () => 'chrome-extension://own/', onMessage: event('message'), onConnect: event('connect'),
            connectNative: host => {
                native.push(host);
                return {onMessage: {addListener: answer => queueMicrotask(() => answer({type: 'agents', workspaces: []}))},
                    onDisconnect: {addListener() {}}, postMessage() {}, disconnect() {}};
            },
        },
    };
    load(context, extension, ['background.js']);
    return sent => new Promise(resolve => events.message(sent, {url: 'chrome-extension://own/popup.html'}, resolve));
}

test('the background scripts have their own pins, hosts and messages', async () => {
    const storage = new Map(), native = [];
    const office = background(OFFICE, storage, native), clanker = background(CLANKER, storage, native);
    const recipient = name => ({workspace: {id: 1, path: '/work'}, agent: {id: 1, name}});
    assert.ok((await office(message(OFFICE, 'pin', {tabId: 7, recipient: recipient('Ada')}))).ok);
    assert.ok((await clanker(message(CLANKER, 'pin', {tabId: 7, recipient: recipient('Bob')}))).ok);
    assert.equal((await office(message(OFFICE, 'pinned', {tabId: 7}))).value.agent.name, 'Ada');
    assert.ok((await clanker(message(CLANKER, 'unpin', {tabId: 7}))).ok);
    assert.equal((await office(message(OFFICE, 'pinned', {tabId: 7}))).value.agent.name, 'Ada');
    assert.ok(!(await office(message(CLANKER, 'agents'))).ok);
    assert.ok(!(await clanker(message(OFFICE, 'agents'))).ok);
    assert.ok((await office(message(OFFICE, 'agents'))).ok);
    assert.deepEqual(native, ['com.clanker.office_design']);
});
