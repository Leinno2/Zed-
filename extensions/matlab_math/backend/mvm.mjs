import { spawn } from 'node:child_process';
import { EventEmitter, once } from 'node:events';
import { existsSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { setTimeout as delay } from 'node:timers/promises';

const base = dirname(fileURLToPath(import.meta.url));
const maxMessage = 16 * 1024 * 1024;

export class Mvm extends EventEmitter {
    #child;
    #buffer = Buffer.alloc(0);
    #serial = 0;
    #pending = new Map();
    #configuration;
    #closed = false;
    #stopping = false;

    constructor({
        installation = 'D:\\MATLAB\\R2025b',
        server = join(base, '..', 'runtime', 'out', 'index.js'),
        directory,
        environment = process.env,
        connect = true,
    } = {}) {
        super();
        if (!existsSync(server) || !existsSync(join(dirname(server), '..', 'matlab', 'initmatlabls.m'))) {
            throw new Error('未找到配套的 MATLAB Language Server 1.3.16 和 MATLAB 支持目录。');
        }
        if (!existsSync(join(installation, 'bin', 'matlab.exe'))) {
            throw new Error('找不到 MATLAB。请检查安装目录 ' + installation);
        }
        this.#configuration = {
            installPath: installation,
            matlabConnectionTiming: connect ? 'onStart' : 'never',
            indexWorkspace: false,
            telemetry: false,
            signIn: false,
            prewarmGraphics: false,
            defaultEditor: false,
        };
        const child = spawn(process.execPath, [
            server, '--stdio', '--matlabInstallPath', installation,
            '--matlabConnectionTiming', this.#configuration.matlabConnectionTiming,
        ], {
            cwd: directory, env: environment, windowsHide: true, stdio: ['pipe', 'pipe', 'pipe'],
        });
        this.#child = child;
        child.on('error', error => this.#fail(error));
        child.stdin.on('error', error => this.#fail(error));
        child.stdout.on('error', error => this.#fail(error));
        child.stdout.on('data', chunk => {
            try {
                this.#read(chunk);
            } catch (error) {
                this.#fail(error);
            }
        });
        child.stderr.on('data', chunk => this.emit('diagnostic', chunk.toString('utf8')));
        child.once('close', code => {
            this.#closed = true;
            this.#fail(new Error('MATLAB 连接进程已退出，退出码 ' + code));
            this.emit('exit', code);
        });
    }

    get pid() { return this.#child.pid; }

    #fail(error) {
        for (const pending of this.#pending.values()) pending.reject(error);
        this.#pending.clear();
        if (!this.#stopping) this.emit('failure', error);
    }

    #read(chunk) {
        this.#buffer = Buffer.concat([this.#buffer, chunk]);
        for (;;) {
            const index = this.#buffer.indexOf('\r\n\r\n');
            if (index < 0) {
                if (this.#buffer.length > 4096) throw new Error('语言服务响应头过长。');
                return;
            }
            const header = this.#buffer.toString('ascii', 0, index);
            const size = Number(/^Content-Length:\s*(\d+)\s*$/im.exec(header)?.[1]);
            if (!Number.isSafeInteger(size) || size <= 0 || size > maxMessage) {
                throw new Error('语言服务响应长度无效。');
            }
            const end = index + 4 + size;
            if (this.#buffer.length < end) return;
            const message = JSON.parse(this.#buffer.toString('utf8', index + 4, end));
            this.#buffer = this.#buffer.subarray(end);
            this.#receive(message);
        }
    }

    #send(fields) {
        if (this.#closed || !this.#child.stdin.writable) throw new Error('MATLAB 连接已关闭。');
        const body = JSON.stringify({ jsonrpc: '2.0', ...fields });
        const size = Buffer.byteLength(body);
        if (size > maxMessage) throw new Error('请求超出大小限制。');
        this.#child.stdin.write('Content-Length: ' + size + '\r\n\r\n' + body);
    }

    #receive({ id, method, params, result, error }) {
        if (method && id != null) {
            if (method === 'workspace/configuration') {
                this.#send({ id, result: params.items.map(item => item.section === 'MATLAB' ? this.#configuration : null) });
            } else if (method === 'workspace/workspaceFolders') {
                this.#send({ id, result: [] });
            } else if (['client/registerCapability', 'client/unregisterCapability', 'window/workDoneProgress/create', 'workspace/semanticTokens/refresh'].includes(method)) {
                this.#send({ id, result: null });
            } else {
                this.#send({ id, error: { code: -32601, message: 'Unsupported request' } });
            }
            return;
        }
        if (method === 'evalResponse' || method === 'fevalResponse') {
            id = params.requestId;
            result = params.result;
        }
        if (id != null) {
            const pending = this.#pending.get(id);
            if (pending && pending.response === method) {
                this.#pending.delete(id);
                if (error) pending.reject(new Error(error.message));
                else pending.resolve(result);
            }
            return;
        }
        if (method === 'matlab/launchfailed') this.#fail(new Error('MATLAB 启动失败。请检查授权和启动日志。'));
        if (!this.#stopping && method === 'matlab/connection/update/server' && params?.connectionStatus === 'disconnected') {
            this.#fail(new Error('MATLAB 已断开，尚未结束的计算结果未知。'));
        }
        if (method === 'window/logMessage') this.emit('diagnostic', params.message);
        if (method && method !== 'telemetry/logdata') this.emit('notification', method, params);
    }

    #request(method, params, response, timeout = 0) {
        const id = ++this.#serial;
        const { resolve, reject, promise } = Promise.withResolvers();
        this.#pending.set(id, { resolve, reject, response });
        try {
            this.#send(response ? { method, params: { ...params, requestId: id } } : { id, method, params });
        } catch (error) {
            this.#pending.delete(id);
            reject(error);
        }
        if (!timeout) return promise;
        const timer = setTimeout(() => {
            this.#pending.delete(id);
            reject(new Error(method + ' 超时，结果未知。'));
        }, timeout);
        return promise.finally(() => clearTimeout(timer));
    }

    async initialize() {
        await this.#request('initialize', {
            processId: process.pid,
            rootUri: null,
            workspaceFolders: [],
            clientInfo: { name: 'Zed Math', version: '1' },
            capabilities: { workspace: { configuration: true, workspaceFolders: true } },
        }, undefined, 15000);
        this.#send({ method: 'initialized', params: {} });
    }

    evaluate(command) {
        return this.#request('evalRequest', { command, isUserEval: true }, 'evalResponse');
    }

    async call(functionName, nargout, args = [], timeout = 30000) {
        const result = await this.#request('fevalRequest', { functionName, nargout, args, isUserEval: false }, 'fevalResponse', timeout);
        if (result?.error) throw new Error(result.error.msg ?? 'MATLAB 函数调用失败。');
        if (nargout === 0) return;
        if (!Array.isArray(result?.result) || result.result.length !== nargout) {
            throw new Error(functionName + ' 的返回值与请求不符。');
        }
        return nargout === 1 ? result.result[0] : result.result;
    }

    interrupt() { this.#send({ method: 'interruptRequest', params: {} }); }
    resume() { this.#send({ method: 'unpauseRequest', params: {} }); }

    async stop() {
        if (this.#closed || this.#stopping) return;
        this.#stopping = true;
        try {
            await this.#request('shutdown', null, undefined, 10000);
            this.#send({ method: 'exit' });
        } finally {
            this.#child.stdin.end();
        }
        if (!this.#closed) {
            await Promise.race([once(this.#child, 'close'), delay(8000, null, { ref: false })]);
            if (!this.#closed) throw new Error('连接进程未确认退出。');
        }
    }
}
