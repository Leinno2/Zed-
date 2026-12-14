'use strict';

const host = window.chrome.webview;
const byId = id => document.getElementById(id);
const send = (type, payload) => host.postMessage({ api: 1, type, payload });
const colors = ['blue', 'teal', 'orange'];
const canvas = byId('board');
const scrolling = byId('viewport') ?? byId('list');
const draft = byId('draft');
const nodes = Array.from({ length: 30 }, (_, index) => ({
    x: 38 + (index % 5) * 228,
    y: 44 + Math.floor(index / 5) * 144 + (index % 2) * 36,
    color: colors[index % 3],
}));
let selected = 0;
let zoom = 1;

function capture() {
    return {
        selected, zoom,
        nodes: canvas ? nodes : undefined,
        scroll: [scrolling.scrollLeft, scrolling.scrollTop],
        draft: draft?.value,
        range: draft && [draft.selectionStart, draft.selectionEnd],
    };
}

function render() {
    if (canvas) {
        canvas.setAttribute('width', 1400 * zoom);
        canvas.setAttribute('height', 980 * zoom);
        byId('reset').textContent = Math.round(zoom * 100) + '%';
        byId('selection').textContent = '节点 ' + (selected + 1);
    }
    nodes.forEach((node, index) => {
        const element = byId('node-' + index);
        if (!canvas) {
            element.setAttribute('aria-pressed', selected === index);
            return;
        }
        element.setAttribute('transform', 'translate(' + node.x + ' ' + node.y + ')');
        element.setAttribute('aria-selected', selected === index);
        element.dataset.color = node.color;
        if (index && index % 5) {
            const previous = nodes[index - 1];
            const from = previous.x + 120;
            const to = node.x;
            const center = (from + to) / 2;
            byId('link-' + index).setAttribute('d',
                'M ' + from + ' ' + (previous.y + 25) +
                ' C ' + center + ' ' + (previous.y + 25) + ' ' +
                center + ' ' + (node.y + 25) + ' ' + to + ' ' + (node.y + 25));
        }
    });
}

function choose(index, reveal = false) {
    if (!Number.isInteger(index) || !nodes[index]) return;
    selected = index;
    render();
    if (reveal) byId('node-' + index).scrollIntoView({ block: 'nearest', inline: 'nearest' });
}

function zoomTo(value) {
    zoom = Math.min(2.5, Math.max(0.4, Math.round(value * 10) / 10));
    render();
}

function svg(name, attributes = {}) {
    const element = document.createElementNS('http://www.w3.org/2000/svg', name);
    for (const [key, value] of Object.entries(attributes)) element.setAttribute(key, value);
    return element;
}

if (canvas) {
    nodes.forEach((node, index) => {
        const group = svg('g', { id: 'node-' + index, 'data-index': index, role: 'option' });
        const text = svg('text', { x: 60, y: 30 });
        text.textContent = '节点 ' + (index + 1);
        group.append(svg('rect', { width: 120, height: 50, rx: 10 }), text);
        byId('nodes').append(group);
        if (index && index % 5) byId('links').append(svg('path', { id: 'link-' + index }));
    });
    let drag;
    canvas.addEventListener('pointerdown', event => {
        const target = event.target.closest('[data-index]');
        if (!target || event.button !== 0) return;
        choose(Number(target.dataset.index));
        send('broadcast', { selected });
        canvas.setPointerCapture(event.pointerId);
        drag = { id: event.pointerId, x: event.clientX, y: event.clientY, node: { ...nodes[selected] }, index: selected };
    });
    canvas.addEventListener('pointermove', event => {
        if (event.pointerId !== drag?.id) return;
        const node = nodes[drag.index];
        node.x = Math.max(2, Math.min(1278, drag.node.x + (event.clientX - drag.x) / zoom));
        node.y = Math.max(2, Math.min(928, drag.node.y + (event.clientY - drag.y) / zoom));
        render();
    });
    canvas.addEventListener('lostpointercapture', () => { drag = null; });
    scrolling.addEventListener('wheel', event => {
        if (event.ctrlKey) {
            event.preventDefault();
            zoomTo(zoom - Math.sign(event.deltaY) / 10);
        }
    }, { passive: false });
    byId('plus').onclick = () => zoomTo(zoom + 0.1);
    byId('minus').onclick = () => zoomTo(zoom - 0.1);
    byId('reset').onclick = () => zoomTo(1);
} else {
    nodes.forEach((node, index) => {
        const button = document.createElement('button');
        button.id = 'node-' + index;
        button.textContent = '节点 ' + (index + 1);
        button.onclick = () => { choose(index); send('broadcast', { selected }); };
        scrolling.append(button);
    });
    byId('palette').onclick = event => {
        const color = event.target.dataset.color;
        if (colors.includes(color)) send('broadcast', { color, selected });
    };
}

host.addEventListener('message', event => {
    const { api, type, payload, request } = event.data;
    if (api !== 1) return;
    if (type === 'theme') document.documentElement.classList.toggle('light', payload.light);
    if (type === 'broadcast') {
        choose(payload.selected, true);
        if (canvas && colors.includes(payload.color)) {
            nodes[selected].color = payload.color;
            render();
        }
    }
    if (type === 'capture') send('state', { request, state: capture() });
    if (type === 'restore') {
        if (canvas && payload.nodes?.length === nodes.length) nodes.splice(0, nodes.length, ...payload.nodes);
        choose(payload.selected);
        zoomTo(payload.zoom);
        if (draft) {
            draft.value = payload.draft ?? '';
            if (payload.range) draft.setSelectionRange(...payload.range);
        }
        scrolling.scrollTo(...payload.scroll);
        send('restored', { request });
    }
});
render();
send('ready', {});
