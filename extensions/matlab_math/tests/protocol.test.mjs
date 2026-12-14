import assert from 'node:assert/strict';
import { EventEmitter, once } from 'node:events';
import { mkdtemp, writeFile } from 'node:fs/promises';
import path from 'node:path';
import { PassThrough } from 'node:stream';
import { test } from 'node:test';
import { setTimeout as delay } from 'node:timers/promises';
import { Controller } from '../backend/controller.mjs';
import { contains, prepare, samePath, searchScope, validatePath, verifySaved } from '../backend/documents.mjs';
import { Session } from '../backend/session.mjs';
import { Mvm } from '../backend/mvm.mjs';
import { connect, listen, receive, send } from '../backend/terminal.mjs';

const root = 'H:\\temp\\Zed-test';
assert.equal(path.resolve(process.env.TEMP), path.join(root, 'temp'));
const project = await mkdtemp(path.join(root, 'tests', 'protocol-'));

test('match directory boundaries and reject unsupported paths', () => {
    const first = path.join(project, '实验 A');
    assert.equal(contains(first, first.toUpperCase()), true);
    assert.equal(contains(first, path.join(first, '依赖')), true);
    assert.equal(contains(first, first + '2'), false);
    assert.equal(contains(first, project), false);
    assert.equal(samePath(first, first.toUpperCase()), true);
    for (const file of ['..\\entry.m', 'sample.m', first + ';dep\\sample.m', first + '\\sample.txt',
        first + '\\sample.m:other.m', '\\\\share\\project\\sample.m', '']) {
        assert.throws(() => validatePath(file));
    }
});

test('enter special folders via their parent without scanning siblings', () => {
    for (const name of ['private', '+mathpkg', '@Example', 'resources', 'PRIVATE']) {
        const directory = path.join(project, name, 'nested');
        assert.deepEqual(searchScope(directory), { directory: project, recursive: false });
    }
    for (const name of ['libraries', 'private2', 'resources-new']) {
        const directory = path.join(project, name);
        assert.deepEqual(searchScope(directory), { directory, recursive: true });
    }
    assert.throws(() => searchScope(path.parse(project).root));
});

test('use saved UTF-8 bytes for selection, reject a changed file', async () => {
    const file = path.join(project, "中文与单引号'.m");
    const text = "%% 实验一\n% 未选择的内容\n值 = 3;\n";
    const data = { text, path: file, command: 'run-selection', selections: 1,
        start: Buffer.byteLength(text.slice(0, text.indexOf('值'))), end: Buffer.byteLength(text) - 1, cursor: 0 };
    await writeFile(file, '\ufeff' + text.replaceAll('\n', '\r\n'));
    assert.equal(await prepare(null, data), '值 = 3;');
    for (const changes of [{ selections: 2 }, { end: data.start }, { start: data.start + 1 },
        { start: -1 }, { end: 1e8 }, { cursor: 1.5 }, { start: 0, end: data.start }]) {
        await assert.rejects(prepare(null, { ...data, ...changes }));
    }
    await writeFile(file, text.replace('3', '4'));
    await assert.rejects(verifySaved(data), /磁盘内容/);
    await writeFile(file, Buffer.of(0xff, 0xfd));
    await assert.rejects(verifySaved(data));
});

test('missing runtime fails before server launch', () => {
    assert.throws(() => new Mvm({ server: path.join(project, 'missing', 'index.js') }), /Language Server/);
});

test('reject invalid JSON, incompatible frames and oversize partial messages', () => {
    const stream = new PassThrough();
    const failures = [];
    const messages = [];
    receive(stream, value => messages.push(value), error => failures.push(error));
    stream.write('not JSON\n');
    stream.write('{"api":2,"type":"ready"}\n');
    stream.write('0'.repeat(8 * 1024 * 1024 + 1));
    const bytes = Buffer.from('{"type":"line","api":1,"code":"中文"}\n');
    stream.write(bytes.subarray(0, bytes.length - 5));
    stream.end(bytes.subarray(bytes.length - 5));
    assert.equal(failures.length, 3);
    assert.deepEqual(messages, [{ api: 1, type: 'line', code: '中文' }]);
});

test('Windows pipe authenticates reconnects and replays only missing output', { timeout: 10000 }, async t => {
    const frames = [{ sequence: 1, text: '第一行' }];
    const inputs = [];
    const session = Object.assign(new EventEmitter(), {
        id: 'test', sequence: 1, status: { phase: 'READY', prompt: '>> ' },
        replay(after) { return { events: frames.filter(event => event.sequence > after), truncated: false }; },
        submit(code) { inputs.push(code); },
    });
    const server = await listen(session);
    t.after(() => server.close());
    const ticket = JSON.parse(server.ticket);
    const seen = [];
    const errors = [];
    const attach = credentials => connect(JSON.stringify(credentials),
        message => seen.push(message), error => errors.push(error));
    const until = async predicate => {
        while (!predicate()) await delay(10, null, { signal: t.signal });
    };
    for (const changes of [{ session: 'expired' }, { key: ticket.key + 'wrong' }, { key: 'ab'.repeat(32) }]) {
        await once(attach({ ...ticket, ...changes }), 'close');
        assert.deepEqual(seen, []);
    }
    const first = attach(ticket);
    await until(() => seen.some(frame => frame.type === 'status'));
    send(first, 'line', { code: 'x=1;' });
    await until(() => inputs.length);
    const closed = once(first, 'close');
    first.end();
    await closed;
    frames.push({ sequence: ++session.sequence, text: '第二行' });
    const second = attach(ticket);
    await until(() => seen.filter(frame => frame.type === 'status').length === 2);
    assert.deepEqual(seen.filter(frame => frame.type === 'output').map(frame => frame.text), ['第一行', '第二行']);
    assert.deepEqual(inputs, ['x=1;']);
    assert.deepEqual(errors, []);
    second.end();
});

test('refuse takeover and duplicate submissions while a computation is busy', async () => {
    let stops = 0;
    const session = Object.assign(new EventEmitter(), {
        executing: true, idle: false, status: { phase: 'BUSY', busy: true },
        interrupt() { throw new Error('模拟中断被拒绝'); },
        stop() { stops++; },
    });
    const controller = new Controller(session);
    assert.throws(() => controller.submit('x=1;'), /正忙/);
    await assert.rejects(controller.stop('idle'), /未切换/);
    await assert.rejects(controller.stop('interrupt'), /中断被拒绝/);
    assert.equal(stops, 0);
    assert.equal(controller.status.phase, 'BUSY');
    session.executing = false;
    await controller.stop('idle');
    assert.equal(stops, 1);
});

test('join connection and genuine idle after a late getpid or read response', { timeout: 3000 }, async () => {
    const mvm = new EventEmitter();
    const prompt = idle => mvm.emit('notification', 'mvmPromptChange', { state: 'READY', isIdle: idle });
    mvm.initialize = async () => {
        prompt(true);
        mvm.emit('notification', 'mvmStateChange', { state: 'connected' });
    };
    mvm.call = async () => {
        prompt(false);
        return 101;
    };
    const session = new Session({}, mvm);
    const opening = session.start();
    await delay(15);
    assert.equal(session.pid, 101);
    assert.equal(session.status.phase, 'STARTING');
    assert.equal(session.idle, false);
    prompt(true);
    await opening;
    assert.equal(session.idle, true);
    const reading = session.maintenance(async () => {
        prompt(false);
        return 'value';
    });
    await delay(15);
    assert.equal(session.idle, false);
    prompt(true);
    assert.equal(await reading, 'value');
    assert.equal(session.idle, true);
    assert.equal(session.status.first, true);
    assert.equal(session.version, 0);
});

test('connection failure while waiting for the idle prompt cancels startup', { timeout: 3000 }, async () => {
    const mvm = new EventEmitter();
    mvm.initialize = async () => {
        mvm.emit('notification', 'mvmStateChange', { state: 'connected' });
        mvm.emit('notification', 'mvmPromptChange', { state: 'READY', isIdle: true });
    };
    mvm.call = async () => {
        mvm.emit('notification', 'mvmPromptChange', { state: 'BUSY', isIdle: false });
        setImmediate(() => mvm.emit('failure', new Error('连接中断')));
        return 123;
    };
    const session = new Session({}, mvm);
    await assert.rejects(session.start(), /连接中断/);
    assert.equal(session.status.phase, 'OFFLINE');
    assert.equal(session.idle, false);
});
