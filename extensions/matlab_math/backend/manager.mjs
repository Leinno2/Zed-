import { mkdirSync } from 'node:fs';
import path from 'node:path';
import { Controller } from './controller.mjs';
import { Session } from './session.mjs';
import { listen, receive, send } from './terminal.mjs';
import { validatePath } from './documents.mjs';

let generation;
let service;
let server;
let shutdown;
let disconnected = false;
let pending;

async function verify(request) {
    if (pending || shutdown) throw new Error('文档请求已失效。');
    pending = { request, ...Promise.withResolvers() };
    const timeout = setTimeout(() => pending.reject(new Error('编辑器确认超时，未运行。')), 6000);
    try {
        emit('verify', { request });
        await pending.promise;
    } finally {
        clearTimeout(timeout);
        pending = undefined;
    }
}

function emit(type, fields = {}) {
    if (!disconnected) send(process.stdout, type, { ...fields, generation });
}

function failure(error, fatal = false) {
    emit('failure', { message: error.message ?? String(error), fatal });
}

async function start(file) {
    validatePath(file);
    const directory = process.cwd();
    const preferences = path.join(directory, 'preferences');
    mkdirSync(preferences, { recursive: true });
    const environment = {
        ...process.env,
        MATLAB_PREFDIR: preferences,
        MATLABPATH: [path.join(import.meta.dirname, 'matlab'), process.env.MATLABPATH].filter(Boolean).join(';'),
    };
    const session = new Session({ environment, directory });
    service = new Controller(session);
    service.on('status', ({ prompt, ...data }) => emit('status', { data }));
    service.on('firstExecution', ({ source }) => emit('open', { view: 'workspace', source }));
    service.on('completed', data => emit('completed', { data }));
    service.on('failure', error => {
        failure(error, service.status.phase === 'OFFLINE');
        if (service.status.phase === 'OFFLINE') {
            process.exitCode = 1;
            stop('close').catch(failure);
        }
    });
    service.activate(file);
    server = await listen(service);
    if (shutdown) {
        server.close();
        return;
    }
    emit('terminal', { ticket: server.ticket });
    await session.start();
}

function stop(mode) {
    if (shutdown) return shutdown;
    shutdown = (async () => {
        try {
            if (mode !== 'idle') pending?.reject(new Error('会话正在结束。'));
            await service?.stop(mode);
        } catch (error) {
            if (mode !== 'close' && !disconnected) {
                emit('refused', { message: error.message, busy: service.status.busy });
                shutdown = undefined;
                return;
            }
            failure(error);
            process.exitCode = 1;
        }
        server?.close();
        if (!process.exitCode) emit('stopped');
        process.stdin.pause();
        process.stdin.destroy();
    })();
    return shutdown;
}

async function dispatch(message) {
    if (message.type === 'start' && generation === undefined) {
        if (!Number.isSafeInteger(message.generation) || message.generation < 1) throw new Error('服务代次无效。');
        generation = message.generation;
        try {
            await start(message.path);
        } catch (error) {
            if (!shutdown) {
                failure(error, true);
                process.exitCode = 1;
                await stop('close');
            }
        }
        return;
    }
    if (!service || message.generation !== generation) throw new Error('连接已过期。');
    if (shutdown) return;
    switch (message.type) {
        case 'activate':
            service.activate(message.path);
            break;
        case 'document': {
            const { request } = message;
            if (!Number.isSafeInteger(request) || request <= 0) throw new Error('文档请求编号无效。');
            try {
                await service.execute(message.data, () => verify(request));
            } catch (error) {
                service.note(error.message);
                failure(error);
            } finally {
                emit('document-end', { request });
            }
            break;
        }
        case 'verified':
            if (pending && pending.request === message.request) {
                if (message.valid === true) pending.resolve();
                else pending.reject(new Error((message.message || '文档已改变') + '，已取消执行。'));
            }
            break;
        case 'request': {
            const { request, method, payload } = message;
            if (!Number.isSafeInteger(request) || request <= 0) throw new Error('无效请求。');
            try {
                const data = await service.request(method, payload);
                emit('response', { request, data });
            } catch (error) {
                emit('response', { request, error: error.message });
            }
            break;
        }
        case 'interrupt':
            pending?.reject(new Error('文档请求已取消。'));
            service.interrupt();
            break;
        case 'note':
            if (typeof message.message === 'string') service.note(message.message.slice(0, 1024));
            break;
        case 'stop':
            if (!['close', 'idle', 'interrupt'].includes(message.mode)) throw new Error('无效结束方式。');
            await stop(message.mode);
            break;
        default:
            throw new Error('不支持的服务消息。');
    }
}

function detach() {
    disconnected = true;
    stop('close').catch(error => {
        process.stderr.write(error.message + '\n');
        process.exitCode = 1;
    });
}

process.stdout.on('error', detach);
process.stdin.on('end', detach);
process.stdin.on('error', detach);
receive(process.stdin, message => dispatch(message).catch(failure), failure);
