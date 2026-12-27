// Choose the office that gets the comments of the current tab as tickets.
const {MESSAGE} = ClankerOfficeDesignProtocol;
const status = document.getElementById('status');
const list = document.getElementById('floors');

async function call(message) {
    const response = await chrome.runtime.sendMessage(message);
    if (!response?.ok) throw new Error(response?.error ?? 'The extension did not answer.');
    return response.value;
}

// Change the review of the tab, then return the user to the page.
async function finish(message) {
    try {
        await call(message);
        window.close();
    } catch (error) {
        showError(error);
    }
}

function showError(error) {
    status.hidden = false;
    status.className = 'error';
    status.textContent = error.message;
    const retry = document.createElement('button');
    retry.id = 'retry';
    retry.type = 'button';
    retry.textContent = 'Retry';
    retry.addEventListener('click', load);
    status.append(' ', retry);
}

// The controls of a pinned tab. They must also work when the Office is not running.
function renderPin(tabId, pinned) {
    const pinBox = document.getElementById('pin');
    pinBox.hidden = document.getElementById('mode').hidden = !pinned;
    if (pinned) {
        const name = document.getElementById('pinned');
        name.textContent = name.title = (pinned.paused ? 'Paused: ' : 'Sending to ') + pinned.floor.name;
        const toggle = document.getElementById('toggle');
        toggle.textContent = pinned.paused ? 'Resume' : 'Pause';
        toggle.onclick = () => finish({type: pinned.paused ? MESSAGE.resume : MESSAGE.pause, tabId});
        document.getElementById('stop').onclick = () => finish({type: MESSAGE.unpin, tabId});
        for (const [id, builder] of [['single', false], ['builder', true]]) {
            const button = document.getElementById(id);
            button.setAttribute('aria-pressed', String(pinned.builder === builder));
            button.onclick = () => finish({type: MESSAGE.mode, tabId, builder});
        }
    }
}

function samePin(pinned, floor) {
    return pinned?.floor.id === floor.id && pinned.floor.path === floor.path;
}

function render(tabId, floors, pinned) {
    list.replaceChildren();
    const found = floors.some(floor => samePin(pinned, floor));
    status.hidden = floors.length > 0 && (!pinned || found);
    status.className = '';
    status.textContent = floors.length ? `${pinned?.floor.name} is not open. Choose an office for this tab.`
        : 'No office is open.';
    for (const {id, path, name} of floors) {
        const button = document.createElement('button');
        button.type = 'button';
        button.className = 'floor';
        button.title = path;
        if (samePin(pinned, {id, path})) button.classList.add('pinned');
        const title = document.createElement('span');
        title.textContent = name;
        const folder = document.createElement('small');
        folder.textContent = path;
        button.append(title, folder);
        button.addEventListener('click', () => finish({type: MESSAGE.pin, tabId, floor: {id, path, name}}));
        list.append(button);
    }
}

async function load() {
    status.hidden = false;
    status.className = '';
    status.textContent = 'Loading offices...';
    try {
        const [tab] = await chrome.tabs.query({active: true, currentWindow: true});
        const pinned = await call({type: MESSAGE.pinned, tabId: tab.id});
        renderPin(tab.id, pinned);
        render(tab.id, await call({type: MESSAGE.floors}), pinned);
    } catch (error) {
        showError(error);
    }
}

load();
