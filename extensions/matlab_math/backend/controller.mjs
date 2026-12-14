import { EventEmitter } from 'node:events';
import { randomUUID } from 'node:crypto';
import { setTimeout as delay } from 'node:timers/promises';
import { Directory, invoke, prepare, samePath, validatePath, verifySaved } from './documents.mjs';

const answerPhases = ['INPUT', 'PAUSE', 'MORE', 'COMPLETING_BLOCK'];
const terminalPhases = ['OFFLINE', 'CLOSING', 'CLOSED'];

function bound(value, min, max) {
    if (!Number.isSafeInteger(value) || value < min || value > max) throw new Error('页范围无效。');
    return value;
}

export class Controller extends EventEmitter {
    #session;
    #directory = new Directory();
    #active;
    #synced;
    #problem;
    #document;
    #terminal;
    #reads = [];
    #variables = new Map();
    #working = false;
    #stopping = false;
    #previous;

    constructor(session) {
        super();
        this.#session = session;
        for (const event of ['output', 'failure', 'completed', 'firstExecution']) {
            session.on(event, data => this.emit(event, data));
        }
        session.on('status', () => {
            if (session.idle) queueMicrotask(() => this.#pump());
            this.#publish();
        });
    }

    get id() { return this.#session.id; }
    get sequence() { return this.#session.sequence; }
    replay(after) { return this.#session.replay(after); }

    get status() {
        const current = this.#session.status;
        const status = { ...current, folder: this.#directory.folder, directoryRevision: this.#directory.revision };
        if (terminalPhases.includes(current.phase)) return status;
        if (current.phase === 'STARTING' || current.busy) return status;
        if (this.#stopping || this.#synced !== this.#active || this.#terminal || this.#document) {
            return { ...status, idle: false, phase: this.#stopping ? 'CLOSING' : 'SYNC', prompt: '' };
        }
        return { ...status, idle: true, phase: 'READY', prompt: '>> ', problem: this.#problem };
    }

    #publish() {
        const status = this.status;
        const next = JSON.stringify(status);
        if (this.#previous !== next) {
            this.#previous = next;
            this.emit('status', status);
        }
    }

    activate(file) {
        if (this.#stopping) throw new Error('会话正在结束。');
        this.#active = { file: validatePath(file) };
        this.#publish();
        this.#pump();
    }

    note(message) {
        this.#session.note(message);
    }

    interrupt() {
        if (this.#document || this.#terminal) {
            this.#document?.reject(new Error('已取消等待执行的请求。'));
            this.#terminal?.reject(new Error('已取消等待执行的请求。'));
            this.#document = this.#terminal = undefined;
            this.#publish();
        }
        this.#session.interrupt();
    }

    #accept() {
        if (this.#stopping || terminalPhases.includes(this.#session.status.phase)) {
            throw new Error('会话不可用，请结束后重试。');
        }
        if (this.#session.executing || this.#document || this.#terminal) {
            throw new Error('MATLAB 正忙，本次请求没有执行。');
        }
    }

    submit(code) {
        if (answerPhases.includes(this.#session.status.phase)) {
            this.#session.submit(code);
            return;
        }
        this.#accept();
        if (!this.status.idle) throw new Error('目录尚未就绪，请稍后重试。');
        if (!code?.trim()) {
            this.emit('status', this.status);
            return;
        }
        const request = this.#terminal = { ...Promise.withResolvers(), active: this.#active, code };
        this.#pump();
        return request.promise;
    }

    execute(data, confirm) {
        this.#accept();
        if (!samePath(data.path, this.#active?.file)) throw new Error('活动文档已改变，请重新运行。');
        const request = this.#document = { ...Promise.withResolvers(), data, confirm, active: this.#active };
        this.#publish();
        this.#pump();
        return request.promise;
    }

    request(method, payload) {
        if (!this.status.idle || this.#reads.length >= 8) throw new Error('等待空闲后刷新。');
        const request = { ...Promise.withResolvers(), method, payload, version: this.#session.version };
        this.#reads.push(request);
        this.#pump();
        return request.promise;
    }

    async #pump() {
        if (this.#working || !this.#session.idle || this.#stopping) return;
        this.#working = true;
        try {
            while (this.#session.idle && !this.#stopping) {
                const active = this.#active;
                if (active && active !== this.#synced) {
                    try {
                        await this.#session.maintenance(mvm => this.#directory.sync(mvm, active.file));
                        this.#problem = undefined;
                    } catch (error) {
                        this.#problem = error.message;
                        if (!this.#stopping && active === this.#active) this.emit('failure', '目录同步失败。' + error.message);
                    }
                    this.#synced = active;
                } else if (this.#document) {
                    const request = this.#document;
                    try {
                        if (request.active !== active) throw new Error('文档已切换，已取消运行。');
                        const code = await this.#session.maintenance(async mvm => {
                            await this.#directory.sync(mvm, active.file);
                            return prepare(mvm, request.data);
                        });
                        this.#problem = undefined;
                        await request.confirm();
                        await verifySaved(request.data);
                        if (this.#stopping || request !== this.#document || this.#active !== active) {
                            throw new Error('请求或文件已改变，已取消本次运行。');
                        }
                        this.#session.note('▶ ' + request.data.path + ' · ' + request.data.command);
                        this.#session.submit(code, request.data.command);
                        request.resolve();
                    } catch (error) {
                        request.reject(error);
                    } finally {
                        if (request === this.#document) this.#document = undefined;
                    }
                } else if (this.#terminal) {
                    const request = this.#terminal;
                    this.#terminal = undefined;
                    try {
                        if (request.active !== active) throw new Error('目录已切换，请确认后重新输入。');
                        if (this.#problem) throw new Error('目录同步失败，未执行。' + this.#problem);
                        this.#session.submit(request.code);
                        request.resolve();
                    } catch (error) {
                        request.reject(error);
                    }
                } else if (this.#reads.length) {
                    const request = this.#reads.shift();
                    try {
                        request.resolve(await this.#read(request));
                    } catch (error) {
                        request.reject(error);
                    }
                } else break;
            }
        } finally {
            this.#working = false;
            if (!this.#session.idle || this.#stopping) {
                for (const request of this.#reads.splice(0)) request.reject(new Error('快照已过期。'));
            }
            this.#publish();
        }
    }

    async #read({ method, payload, version }) {
        const session = this.id;
        if (version !== this.#session.version || payload?.session !== session || payload?.version !== version) {
            throw new Error('快照已过期。');
        }
        const snapshot = options => this.#session.maintenance(mvm =>
            invoke(mvm, 'snapshot', JSON.stringify(options)));
        if (method === 'workspace-list') {
            const start = bound(payload.start, 0, 1000000);
            const count = bound(payload.count, 1, 500);
            const { items, total } = await snapshot({ start, count });
            for (const item of items) {
                if (!item.viewable) continue;
                item.id = this.#variables.get(item.name) ?? randomUUID();
                this.#variables.set(item.name, item.id);
            }
            if (start === 0 && total === items.length) {
                const names = new Set(items.map(item => item.name));
                for (const name of this.#variables.keys()) {
                    if (!names.has(name)) this.#variables.delete(name);
                }
            }
            return { items, total, start, version, session };
        }
        if (method === 'variable-read') {
            const { name, id } = payload;
            if (!id || this.#variables.get(name) !== id) return { missing: true, session, version };
            const row = bound(payload.row, 0, Number.MAX_SAFE_INTEGER);
            const column = bound(payload.column, 0, Number.MAX_SAFE_INTEGER);
            const rows = bound(payload.rows, 1, 80);
            const columns = bound(payload.columns, 1, 20);
            const page = await snapshot({ name, row, rows, column, columns });
            if (page.missing) this.#variables.delete(name);
            return { ...page, row, column, version, session, id };
        }
        throw new Error('没有此只读操作。');
    }

    async stop(mode) {
        if (this.#stopping) throw new Error('会话正在结束。');
        if (mode === 'idle' && (this.#session.executing || this.#document || this.#terminal)) {
            throw new Error('原会话仍在运行，未切换项目。');
        }
        this.#stopping = true;
        try {
            if (this.#session.executing && this.#session.status.phase !== 'OFFLINE') {
                this.interrupt();
                const deadline = Date.now() + 10000;
                while (this.#session.executing && Date.now() < deadline) await delay(50);
                if (this.#session.executing && mode !== 'close') {
                    throw new Error('未确认原计算已停止，已保留原会话。');
                }
            }
            this.#document?.reject(new Error('会话正在结束。'));
            this.#terminal?.reject(new Error('会话正在结束。'));
            this.#document = this.#terminal = undefined;
            for (const request of this.#reads.splice(0)) request.reject(new Error('会话正在结束。'));
            await this.#session.stop();
        } catch (error) {
            this.#stopping = false;
            this.#publish();
            throw error;
        }
    }
}