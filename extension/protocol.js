// Names shared by the popup, the service worker, and the content script.
// Native message keys match crates/office-mcp/src/browser. Classic scripts load this before their own code.
// Another review extension can be in the same page, so each name that it can see is only ours.
globalThis.ClankerOfficeDesignProtocol = Object.freeze({
    HOST: 'com.clanker.office_design',
    NATIVE: Object.freeze({
        agents: 'agents',
        send: 'send',
        status: 'status',
        error: 'error',
    }),
    STATUS: Object.freeze({
        waiting: 'waiting',
        question: 'question',
        sending: 'sending',
        sent: 'sent',
        failed: 'failed',
    }),
    // Messages between extension pages, the service worker, and the content script.
    MESSAGE: Object.freeze({
        agents: 'clanker-office-design-agents',
        pin: 'clanker-office-design-pin',
        unpin: 'clanker-office-design-unpin',
        pinned: 'clanker-office-design-pinned',
        pause: 'clanker-office-design-pause',
        resume: 'clanker-office-design-resume',
        activate: 'clanker-office-design-activate',
        deactivate: 'clanker-office-design-deactivate',
        // A screenshot is one start, one tile per scroll position, and one finish.
        captureStart: 'clanker-office-design-capture-start',
        captureTile: 'clanker-office-design-capture-tile',
        captureFinish: 'clanker-office-design-capture-finish',
    }),
    // Kinds of review target in a send request.
    TARGET: Object.freeze({
        element: 'element',
        text: 'text',
    }),
    ELEMENT: 'clanker-office-design', // The element of the review UI in the page.
    PIN_PREFIX: 'clanker-office-design-pin:',
    SEND_PORT: 'clanker-office-design-send',
    CONTENT_SCRIPTS: ['protocol.js', 'content.js'],
    ERROR: Object.freeze({
        unavailable: 'The browser host is not registered. Start the Office and try again.',
        lost: 'Lost the connection. Check that the Office is running and try again.',
        unpinned: 'Choose an agent for this tab first.',
        capture: 'The screenshot came back empty. Enter sends the comment without it.',
        captureOrder: 'The screenshot tiles arrived out of order. Click the element again.',
        captureScroll: 'The page did not scroll to the next part of the element. Enter sends the comment without a screenshot.',
        captureSize: 'The screenshot is larger than the app accepts. Enter sends the comment without it.',
    }),
});
