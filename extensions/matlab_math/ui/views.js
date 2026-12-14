'use strict';

const host = window.chrome.webview;
const element = id => document.getElementById(id);
const send = (type, payload) => host.postMessage({ api: 1, type, payload });
const workspace = document.body.dataset.view === 'workspace';
const scroll = element('scroll');
const filter = element('filter');
const rowHeight = 29;
const cellWidth = 126;
const pageSize = 200;
let gutter = 72;
let status = {};
let selected = null;
let variable;
let page;
let items = [];
let start = 0;
let sequence = 0;
let pending;
let refreshAgain = false;
let moving = false;
let lastSnapshot;
let lastRequest = 0;

function reset() {
    selected = null;
    lastSnapshot = undefined;
    page = undefined;
    variable = undefined;
    items = [];
    start = 0;
    scroll.scrollTo(0, 0);
    if (workspace) {
        element('total').textContent = '';
        element('items').replaceChildren();
        element('pages').hidden = true;
    } else {
        clearCells();
        element('name').textContent = '数据查看器';
        element('meta').textContent = '';
    }
}

function empty(message = '', link = false) {
    const box = element('empty');
    box.textContent = message;
    box.hidden = !message;
    if (link) {
        const button = document.createElement('button');
        button.textContent = '打开工作区';
        button.onclick = () => send('open', { view: 'workspace' });
        box.append(document.createElement('br'), button);
    }
}

function showStatus(error) {
    const busy = status.busy;
    const states = {
        STARTING: '正在连接 MATLAB…', SYNC: '同步目录中…', PAUSE: '已暂停',
        INPUT: '等待终端输入', COMPLETING_BLOCK: '等待多行输入', MORE: '等待继续',
        BUSY: '计算中', READY: busy ? '计算中' : '就绪', CLOSING: '正在结束会话…',
        CLOSED: '会话已结束', OFFLINE: '连接中断，结果未知',
    };
    const warning = error || status.problem;
    document.body.dataset.status = warning ? 'error' : status.idle ? 'idle' : busy ? 'busy' : 'disconnected';
    element('state').textContent = warning || states[status.phase] || '未连接';
    element('state').title = warning || status.folder || '';
    let detail = '';
    if (lastSnapshot != null && !status.idle) detail = '上次快照 · ' + lastSnapshot;
    else if (status.pid) detail = 'PID ' + status.pid;
    element('detail').textContent = detail;
    element('detail').title = 'MATLAB R2025b · ' + detail;
    if (lastSnapshot == null && !status.idle && !warning) {
        empty(status.phase === 'CLOSED' ? '请打开一个受信任的 MATLAB 文件' : element('state').textContent);
    }
}

function refresh() {
    if (moving || !status.idle || !status.session) return;
    if (pending) {
        refreshAgain = true;
        return;
    }
    if (!workspace && !variable) {
        empty('从工作区选择一个向量、矩阵或表格', true);
        return;
    }
    const data = { session: status.session, version: status.version };
    if (workspace) {
        Object.assign(data, { start, count: pageSize });
    } else {
        const rows = Math.min(80, Math.ceil(scroll.clientHeight / rowHeight) + 9);
        const columns = Math.min(20, Math.ceil(scroll.clientWidth / cellWidth) + 5);
        const row = Math.max(0, Math.min(variable.size[0] - rows, Math.floor(scroll.scrollTop / rowHeight) - 4));
        const column = Math.max(0, Math.min(variable.size[1] - columns, Math.floor(scroll.scrollLeft / cellWidth) - 2));
        Object.assign(data, { name: variable.name, id: variable.id, row, column, rows, columns });
    }
    const request = ++sequence;
    pending = { request, data };
    lastRequest = Date.now();
    send('request', { request, method: workspace ? 'workspace-list' : 'variable-read', data });
}

function received({ request, payload, error }) {
    if (request !== pending?.request) return;
    const data = pending.data;
    pending = undefined;
    if (status.idle && data.session === status.session && data.version === status.version) {
        if (error) showStatus(error);
        else if (payload?.session === status.session && payload.version === status.version) {
            if (workspace && payload.start === start) {
                const visible = JSON.stringify(items) !== JSON.stringify(payload.items) || lastSnapshot == null;
                items = payload.items;
                lastSnapshot = payload.version;
                showStatus();
                if (start > 0 && start >= payload.total) {
                    start = 0;
                    refreshAgain = true;
                } else {
                    if (visible) renderList();
                    element('total').textContent = payload.total + ' 项';
                    element('pages').hidden = payload.total <= pageSize;
                    element('range').textContent = (start + 1) + '–' + (start + items.length);
                    element('previous').disabled = start === 0;
                    element('next').disabled = start + items.length >= payload.total;
                }
            } else if (!workspace && variable?.id === data.id) {
                if (payload.missing) {
                    reset();
                    empty('变量已清除', true);
                } else if (payload.id === data.id) {
                    lastSnapshot = payload.version;
                    showStatus();
                    const same = page && JSON.stringify(page) === JSON.stringify(payload);
                    page = payload;
                    if (!same) renderPage();
                }
            }
        }
    }
    if (refreshAgain) {
        refreshAgain = false;
        refresh();
    }
}

function renderList() {
    const query = filter.value.toLocaleLowerCase().trim();
    const fragment = document.createDocumentFragment();
    if (!items.some(item => item.name === selected)) selected = null;
    for (const item of items) {
        if (query && !item.name.toLocaleLowerCase().includes(query)) continue;
        const row = document.createElement('tr');
        row.dataset.name = item.name;
        row.ariaSelected = String(selected === item.name);
        const open = () => {
            if (!item.viewable || !status.idle) return;
            send('open', { view: 'viewer', data: {
                name: item.name, type: item.type, size: item.size, id: item.id, session: status.session,
            } });
        };
        row.onclick = () => {
            element('items').querySelector('[aria-selected=true]')?.setAttribute('aria-selected', 'false');
            row.ariaSelected = 'true';
            selected = item.name;
        };
        row.ondblclick = open;
        for (const [index, value] of [item.name, item.value, item.size.join(' × '), item.type].entries()) {
            const cell = row.insertCell();
            cell.title = value;
            if (index === 0 && item.viewable) {
                const button = document.createElement('button');
                button.textContent = item.name;
                button.title = '查看 ' + item.name;
                button.onclick = open;
                button.ondblclick = event => event.stopPropagation();
                cell.append(button);
            } else cell.textContent = value;
        }
        fragment.append(row);
    }
    empty(fragment.childElementCount ? '' : items.length ? '本页没有匹配的变量' : '基础工作区为空');
    element('items').replaceChildren(fragment);
}

function clearCells() {
    for (const id of ['columns', 'cells', 'labels']) element(id).replaceChildren();
    element('space').style.width = '0';
    element('space').style.height = '0';
    element('inspector').hidden = true;
    element('value').textContent = '';
    element('address').textContent = '';
}

function cell(role, text, x, y, width) {
    const item = document.createElement('div');
    item.setAttribute('role', role);
    const span = document.createElement('span');
    span.textContent = text;
    item.title = text;
    item.append(span);
    item.style.left = x + 'px';
    item.style.top = y + 'px';
    item.style.width = width + 'px';
    item.style.height = rowHeight + 'px';
    return item;
}

function updateHeadings() {
    element('columns').style.transform = 'translateY(' + scroll.scrollTop + 'px)';
    element('labels').style.transform = 'translateX(' + scroll.scrollLeft + 'px)';
    element('corner').style.transform = 'translate(' + scroll.scrollLeft + 'px,' + scroll.scrollTop + 'px)';
}

function updateSelection() {
    const cells = element('cells');
    cells.querySelector('[aria-selected=true]')?.setAttribute('aria-selected', 'false');
    const current = selected && element('r' + selected.row + 'c' + selected.column);
    element('inspector').hidden = !current;
    if (current) {
        current.ariaSelected = 'true';
        element('address').textContent = '(' + (selected.row + 1) + ', ' + (selected.column + 1) + ')';
        element('value').textContent = current.title;
    } else {
        element('value').textContent = '';
        element('address').textContent = '';
    }
}

function renderPage() {
    const [rows, columns] = page.size;
    if (selected && (selected.row >= rows || selected.column >= columns || variable.type !== page.type)) selected = null;
    variable.size = page.size;
    variable.type = page.type;
    element('meta').textContent = page.size.join(' × ') + ' · ' + page.type;
    gutter = page.type === 'table' ? 114 : 72;
    element('space').style.width = (gutter + columns * cellWidth) + 'px';
    element('space').style.height = ((rows + 1) * rowHeight) + 'px';
    element('corner').style.width = gutter + 'px';
    element('corner').style.height = rowHeight + 'px';
    scroll.setAttribute('aria-rowcount', rows);
    scroll.setAttribute('aria-colcount', columns);
    empty(rows && columns ? '' : '变量为空');
    const left = index => gutter + (page.column + index) * cellWidth;
    const top = index => (page.row + index + 1) * rowHeight;
    element('columns').replaceChildren(...page.headers.map((header, index) =>
        cell('columnheader', header, left(index), 0, cellWidth)));
    element('labels').replaceChildren(...page.labels.map((label, index) =>
        cell('rowheader', label, 0, top(index), gutter)));
    const fragment = document.createDocumentFragment();
    page.rows.forEach((values, rowIndex) => {
        const row = rowIndex + page.row;
        values.forEach((value, columnIndex) => {
            const column = columnIndex + page.column;
            const item = cell('gridcell', value, left(columnIndex), top(rowIndex), cellWidth);
            item.id = 'r' + row + 'c' + column;
            item.setAttribute('aria-rowindex', row + 1);
            item.setAttribute('aria-colindex', column + 1);
            item.onclick = () => {
                selected = { row, column };
                updateSelection();
                scroll.focus({ preventScroll: true });
            };
            fragment.append(item);
        });
    });
    element('cells').replaceChildren(fragment);
    updateSelection();
    const before = [scroll.scrollLeft, scroll.scrollTop];
    scroll.scrollLeft = Math.min(scroll.scrollLeft, Math.max(0, columns * cellWidth + gutter - scroll.clientWidth));
    scroll.scrollTop = Math.min(scroll.scrollTop, Math.max(0, (rows + 1) * rowHeight - scroll.clientHeight));
    updateHeadings();
    if (before[0] !== scroll.scrollLeft || before[1] !== scroll.scrollTop ||
        (page.row && page.row + page.rows.length >= rows && page.row * rowHeight > scroll.scrollTop) ||
        (page.column && page.column + page.headers.length >= columns && page.column * cellWidth > scroll.scrollLeft)) {
        refreshAgain = true;
    }
}

function capture() {
    return {
        selected, variable, start, scroll: [scroll.scrollLeft, scroll.scrollTop],
        filter: filter?.value, range: filter && [filter.selectionStart, filter.selectionEnd],
    };
}

function receiveStatus(data) {
    const previous = status;
    const changed = data.session && previous.session !== data.session;
    if (data.phase === 'CLOSED' || changed && (previous.session || variable && variable.session !== data.session)) reset();
    status = data;
    if (changed || !data.idle || previous.version !== data.version) {
        pending = undefined;
        refreshAgain = false;
    }
    showStatus();
    if (status.idle && (!previous.idle || previous.version !== data.version || changed)) refresh();
}

host.addEventListener('message', event => {
    const { api, type, payload, request } = event.data;
    if (api !== 1) return;
    switch (type) {
        case 'theme':
            document.documentElement.classList.toggle('light', payload.light);
            break;
        case 'status':
            receiveStatus(payload);
            break;
        case 'response':
            received(event.data);
            break;
        case 'open':
            if (!workspace && payload?.id && (!status.session || payload.session === status.session)) {
                if (variable?.id !== payload.id) reset();
                variable = payload;
                element('name').textContent = payload.name;
                element('name').title = payload.name;
                element('meta').textContent = payload.size.join(' × ') + ' · ' + payload.type;
                refresh();
            }
            break;
        case 'capture':
            moving = true;
            pending = undefined;
            send('state', { request, state: capture() });
            break;
        case 'restore':
            selected = payload.selected;
            if (workspace) {
                start = payload.start;
                filter.value = payload.filter ?? '';
                if (payload.range) filter.setSelectionRange(...payload.range);
                renderList();
            } else {
                if (payload.variable && payload.variable.session === status.session) variable = payload.variable;
                updateSelection();
            }
            scroll.scrollTo(...payload.scroll);
            moving = false;
            send('restored', { request });
            setTimeout(refresh, 200);
            break;
        case 'settled':
            moving = false;
            refresh();
            break;
    }
});

if (workspace) {
    filter.oninput = renderList;
    element('previous').onclick = () => { start = Math.max(0, start - pageSize); scroll.scrollTop = 0; refresh(); };
    element('next').onclick = () => { start += pageSize; scroll.scrollTop = 0; refresh(); };
} else {
    let timer;
    const reposition = () => {
        updateHeadings();
        clearTimeout(timer);
        timer = setTimeout(refresh, 80);
    };
    scroll.onscroll = reposition;
    new ResizeObserver(reposition).observe(scroll);
    scroll.onkeydown = event => {
        if (!page || !page.size[0] || !page.size[1]) return;
        const [rows, columns] = page.size;
        let { row, column } = selected ?? { row: 0, column: 0 };
        switch (event.key) {
            case 'ArrowRight': column++; break;
            case 'ArrowLeft': column--; break;
            case 'ArrowDown': row++; break;
            case 'ArrowUp': row--; break;
            case 'Home': column = 0; if (event.ctrlKey) row = 0; break;
            case 'End': column = columns - 1; if (event.ctrlKey) row = rows - 1; break;
            default: return;
        }
        event.preventDefault();
        row = Math.min(rows - 1, Math.max(0, row));
        column = Math.min(columns - 1, Math.max(0, column));
        selected = { row, column };
        const x = Math.min(column * cellWidth, Math.max(scroll.scrollLeft,
            (column + 1) * cellWidth + gutter - scroll.clientWidth));
        const y = Math.min(row * rowHeight, Math.max(scroll.scrollTop,
            (row + 2) * rowHeight - scroll.clientHeight));
        scroll.scrollTo(x, y);
        updateSelection();
    };
}
document.addEventListener('visibilitychange', () => { if (!document.hidden) refresh(); });
setInterval(() => {
    if (pending && Date.now() - lastRequest > 36000) pending = undefined;
    if (!document.hidden && !pending && Date.now() - lastRequest >= 4000) refresh();
}, 1000);
send('ready', {});
