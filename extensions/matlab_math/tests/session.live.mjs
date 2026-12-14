import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { mkdir, mkdtemp, readFile, realpath, writeFile } from 'node:fs/promises';
import path from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';
import { connect, receive, send } from '../backend/terminal.mjs';

const root = 'H:\\temp\\Zed-test';
assert.equal(process.env.TEMP, path.join(root, 'temp'));
assert.equal(process.env.USERPROFILE, path.join(root, 'profiles/home'));
const name = process.env.ZED_MATH_LIVE_PROFILE;
assert.match(name, /^live-[a-z0-9-]+$/);
const profile = path.join(root, 'profiles', name);
const manager = path.join(profile, 'extensions/installed/matlab-math/backend/manager.mjs');
assert.equal(await realpath(manager), manager);
const project = await mkdtemp(path.join(root, 'tests', 'session-'));
const directory = await mkdtemp(path.join(profile, 'service-'));
assert.equal(await realpath(project), project);
assert.equal(await realpath(directory), directory);
const scope = path.join(project, "范围 ' 和空格");
const first = path.join(scope, '实验A');
const second = path.join(scope, '实验B');
const similar = first + '2';
const scratch = path.join(project, 'scratch');
const manual = path.join(project, '个人路径');
const folders = ['private', 'resources', '@Example', '+mathpkg'].map(name => path.join(first, name));
const nested = ['sub1', 'sub2'].map(name => path.join(first, name));
const library = path.join(first, 'utils');
const script = 'xmark = readmatrix("marker.txt");\n';
const file = folder => path.join(folder, 'analysis.m');
const quote = text => "'" + text.replaceAll("'", "''") + "'";
const onPath = folder => 'any(strcmpi(strsplit(path,pathsep),' + quote(folder) + '))';
for (const folder of [scope, first, second, similar, scratch, manual, library, ...nested, ...folders]) {
    await mkdir(folder, { recursive: true });
    await writeFile(file(folder), '\ufeff' + script.replaceAll('\n', '\r\n'));
    await writeFile(path.join(folder, 'marker.txt'), folder === first ? '101' : '202');
}
await writeFile(path.join(library,'onlyA.m'), 'function value=onlyA()\nvalue=101;\nend\n');
await writeFile(path.join(first,'+mathpkg','proof.m'), 'function value=proof()\nvalue=1001;\nend\n');

const start = Date.now();
const log = (...values) => console.log(Date.now() - start, ...values);
const child = spawn(process.execPath, [manager], {
    cwd: directory, windowsHide: true, stdio: ['pipe', 'pipe', 'inherit'],
});
const exited = once(child, 'exit');
const frames = [];
const errors = [];
let sequence = 0;
let state;
let ticket;
let socket;
let attached = false;
let stopped = false;
const message = (type, fields = {}) => send(child.stdin, type, { generation: 1, ...fields });
receive(child.stdout, frame => {
    if (frame.type === 'terminal') { ticket = frame.ticket; return; }
    if (frame.type === 'status') state = frame.data;
    if (frame.type === 'verify') message('verified', { request: frame.request, valid: true });
    if (frame.type === 'failure') log('reported', frame.message);
    if (frame.type === 'stopped') stopped = true;
    frames.push(frame);
}, error => errors.push(error));

async function until(condition, timeout = 20000) {
    const deadline = Date.now() + timeout;
    while (!condition()) {
        if (errors.length) throw errors[0];
        if (Date.now() > deadline || child.exitCode !== null) {
            throw new Error('未完成 ' + condition + '，状态 ' + JSON.stringify(state));
        }
        await delay(35);
    }
}
const activate = async folder => {
    const revision = state.directoryRevision;
    message('activate', { path: file(folder) });
    await until(() => state.idle && state.directoryRevision > revision);
    assert.equal(state.problem, undefined);
    assert.equal(state.folder, folder);
};
async function execute(sendCommand) {
    const version = state.version;
    const offset = frames.length;
    sendCommand();
    await until(() => state.idle && state.version === version + 1, 40000);
    const response = frames.slice(offset).find(frame => frame.type === 'completed');
    assert.equal(response?.data.errorOutput, false);
    assert.equal(response?.data.interrupted, false);
}
const run = code => execute(() => send(socket, 'line', { code }));
const check = code => run('assert(' + code + ');');
const scriptCommand = folder => ({
    path: file(folder), text: script, command: 'run-script', selections: 1, start: 0, cursor: 0, end: 0,
});
const submit = data => message('document', { data, request: ++sequence });
async function read(method, payload, stale = false) {
    const request = ++sequence;
    message('request', { request, method, payload: {
        session: state.session, version: state.version - (stale ? 1 : 0), ...payload,
    } });
    const result = () => frames.find(event => event.type === 'response' && event.request === request);
    await until(result);
    if (result().error) throw new Error(result().error);
    return result().data;
}

try {
    message('start', { path: file(scratch) });
    await until(() => ticket && state?.idle, 180000);
    socket = connect(ticket, event => {
        if (event.type === 'attached') attached = true;
        if (event.type === 'failure' && !event.message.startsWith('目录同步失败。')) errors.push(new Error(event.message));
        if (event.type === 'output' && event.stream) log('MATLAB', event.text.slice(0, 500));
    }, error => errors.push(error));
    await until(() => attached);
    const pid = state.pid;
    log('started', pid, state.folder);
    await run('independent=2026; addpath(' + quote(manual) + ');');
    for (const folder of folders) {
        await activate(folder);
        await check('strcmpi(pwd,' + quote(folder) + ') && ' + onPath(first) +
            ' && ~' + onPath(folder) + ' && ~' + onPath(library) + ' && mathpkg.proof()==1001');
        await activate(scratch);
        await check('~' + onPath(first));
        log('PASS direct entry', path.basename(folder));
    }
    await activate(first);
    await execute(() => submit(scriptCommand(first)));
    await check('xmark==101 && onlyA()==101 && independent==2026');
    for (const child of [...nested,...folders]) {
        await activate(child);
        await check('onlyA()==101 && strcmpi(pwd,' + quote(child) + ') && ' +
            folders.map(folder => '~' + onPath(folder)).join(' && '));
    }
    await activate(second);
    await execute(() => submit(scriptCommand(second)));
    await check("xmark==202 && independent==2026 && isempty(which('onlyA')) && " + onPath(manual));
    await activate(first);
    await activate(similar);
    await check("isempty(which('onlyA'))");
    await activate(scope);
    await activate(first);
    await activate(second);
    await check('onlyA()==101 && independent==2026');
    log('PASS same name, relative data, siblings, common root and boundary');
    await run('addpath(' + quote(library) + ');');
    await activate(scratch);
    await check('onlyA()==101 && ' + onPath(manual));
    const revision = state.directoryRevision;
    const running = run('before=pwd; pause(2); after=pwd;');
    await until(() => state.busy);
    for (const folder of [second, similar, first]) {
        message('activate', { path: file(folder) });
        await delay(130);
        assert.equal(state.directoryRevision, revision);
        assert.equal(state.folder, scratch);
    }
    await running;
    await until(() => state.idle && state.folder === first);
    assert.equal(state.directoryRevision, revision + 1);
    await check('strcmpi(before,after) && strcmpi(after,' + quote(scratch) + ') && strcmpi(pwd,' + quote(first) + ')');
    log('PASS delayed switch coalesced and manual paths preserved');
    const oldVersion = state.version;
    message('activate', { path: file(path.join(project, 'gone')) });
    await until(() => state.idle && state.problem);
    assert.equal(state.version, oldVersion);
    assert.equal(state.folder, first);
    assert.ok(state.problem.includes(first));
    await activate(second);
    const saved = await readFile(file(second), 'utf8');
    await writeFile(file(second), 'shouldNotRun = true;\n');
    submit(scriptCommand(second));
    await until(() => frames.some(frame => frame.type === 'document-end' && frame.request === sequence));
    assert.equal(state.version, oldVersion);
    await writeFile(file(second), saved);
    await check("~exist('shouldNotRun','var') && " + onPath(library) + ' && ' + onPath(manual));
    log('PASS directory failure and changed disk stopped execution');
    await run('signal=reshape(1:96000,48000,2);');
    const listing = await read('workspace-list', { start: 0, count: 200 });
    const { id, name, size } = listing.items.find(item => item.name === 'signal');
    assert.deepEqual(size, [48000, 2]);
    const query = { id, name, row: 47920, rows: 80, column: 0, columns: 2 };
    const page = await read('variable-read', query);
    assert.equal(page.rows.length, 80);
    assert.equal(page.rows.at(-1)[1], '96000');
    await assert.rejects(read('variable-read', query, true), /过期/);
    await assert.rejects(read('variable-read', { ...query, session: 'other' }), /过期/);
    await assert.rejects(read('variable-read', { ...query, rows: 81 }), /范围/);
    assert.equal((await read('variable-read', { ...query, id: 'other' })).missing, true);
    await check('isequal(signal,reshape(1:96000,48000,2))');
    log('PASS page', page.row, page.rows.length, 'rows', JSON.stringify(page).length,
        'chars, no mutation, stale session/version/id and overlong request rejected');
    assert.equal(state.pid, pid);
    assert.equal(frames.filter(event => event.type === 'open').length, 1);
    assert.equal(errors.length, 0);
} finally {
    socket?.end();
    if (child.exitCode === null) {
        message('stop', { mode: 'close' });
        const timer = setTimeout(() => child.stdin.end(), 35000);
        try { await exited; } finally { clearTimeout(timer); }
    }
    log('exit', child.exitCode, 'stopped', stopped);
}
assert.equal(stopped, true);
assert.equal(child.exitCode, 0);
log('PASS live session');
