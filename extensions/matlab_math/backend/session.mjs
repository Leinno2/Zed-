import { EventEmitter } from 'node:events';
import { randomUUID } from 'node:crypto';
import { setTimeout as delay } from 'node:timers/promises';
import { Mvm } from './mvm.mjs';

const waiting = new Set(['INPUT', 'COMPLETING_BLOCK', 'PAUSE', 'MORE']);
const maxHistory = 512 * 1024;

export class Session extends EventEmitter {
    id = randomUUID();
    pid = null;
    version = 0;
    sequence = 0;
    #mvm;
    #phase = 'STARTING';
    #prompt = '';
    #pending = 0;
    #first = true;
    #dirty = false;
    #connected = false;
    #initialized = false;
    #history = [];
    #historyBytes = 0;
    #startup;
    #startupError;
    #closing;
    #interrupted = false;
    #errored = false;
    #maintenance = false;
    #settle;
    #lastOutput = 0;

    constructor(options) {
        super();
        this.#mvm = new Mvm(options);
        this.#mvm.on('notification', (name, data) => this.#notify(name, data));
        this.#mvm.on('failure', error => this.#fail(error));
        this.#mvm.on('diagnostic', message => this.emit('diagnostic', message));
    }

    async start() {
        if (this.#startupError) throw this.#startupError;
        if (this.#closing || this.#startup) throw new Error('会话无法重复启动。');
        this.#startup = Promise.withResolvers();
        const timer = setTimeout(() => this.#fail(new Error('未能在 150 秒内连接 MATLAB，请核查本机许可和启动日志。')), 150000);
        try {
            await Promise.all([this.#startup.promise, this.#mvm.initialize()]);
            this.pid = await this.#mvm.call('feature', 1, ['getpid']);
            if (!Number.isSafeInteger(this.pid) || this.pid <= 0) throw new Error('无法确认 MATLAB 进程。');
            if (this.#phase !== 'READY') throw new Error('MATLAB 启动已取消或状态已改变。');
            this.#initialized = true;
            this.#state();
        } finally {
            clearTimeout(timer);
        }
    }

    #fail(error) {
        if (['CLOSING', 'CLOSED', 'OFFLINE'].includes(this.#phase)) return;
        clearTimeout(this.#settle);
        this.#phase = 'OFFLINE';
        this.#startupError = error;
        this.#startup?.reject(error);
        this.#dirty = false;
        this.#state();
        if (this.#initialized) this.emit('failure', error.message);
    }

    get executing() { return this.#dirty; }

    get idle() {
        return this.#initialized && this.#phase === 'READY' && this.#pending === 0 && !this.#maintenance && !this.#settle;
    }

    get status() {
        const phase = this.#initialized || ['CLOSED', 'CLOSING', 'OFFLINE'].includes(this.#phase)
            ? this.#phase : 'STARTING';
        return {
            session: this.id, pid: this.pid, serverPid: this.#mvm.pid, phase,
            idle: this.idle, busy: this.executing, first: this.#first, version: this.version,
            prompt: phase === 'INPUT' ? this.#prompt : phase === 'COMPLETING_BLOCK' ? '... ' :
                phase === 'PAUSE' || phase === 'MORE' ? '按 Enter 继续，Ctrl+C 中断 ' :
                this.idle ? '>> ' : '',
        };
    }

    #state() {
        if (this.#maintenance && !['OFFLINE', 'CLOSING', 'CLOSED'].includes(this.#phase)) return;
        // MVM can deliver the last output and errors just after the READY notification.
        if (this.idle && this.#dirty && Date.now() - this.#lastOutput < 45) {
            this.#settle = setTimeout(() => {
                this.#settle = undefined;
                this.#state();
            }, 50);
        }
        if (this.idle && this.#dirty) {
            this.#dirty = false;
            this.version++;
            this.emit('completed', {
                version: this.version, interrupted: this.#interrupted, errorOutput: this.#errored,
            });
        }
        this.emit('status', this.status);
    }

    #output(text, stream = 0, clear = false) {
        if (typeof text !== 'string') return;
        if (this.#dirty) this.#lastOutput = Date.now();
        const size = Buffer.byteLength(text);
        const event = { sequence: ++this.sequence, text, stream, clear };
        if (clear) {
            this.#history.length = 0;
            this.#historyBytes = 0;
        }
        this.#history.push({ size, event });
        this.#historyBytes += size;
        while (this.#historyBytes > maxHistory || this.#history.length > 4096) {
            this.#historyBytes -= this.#history.shift().size;
        }
        this.emit('output', event);
    }

    note(message) { this.#output('\n' + message + '\n'); }

    replay(after) {
        const events = this.#history.filter(item => item.event.sequence > after).map(item => item.event);
        return { truncated: (events[0]?.sequence ?? this.sequence + 1) > after + 1, events };
    }

    #notify(name, data) {
        if (['CLOSING', 'CLOSED', 'OFFLINE'].includes(this.#phase)) return;
        switch (name) {
            case 'mvmStateChange':
                if (data.state === 'connected') this.#connected = true;
                else if (this.#connected) this.#fail(new Error('计算连接已断开，未完成的结果未知。'));
                break;
            case 'mvmInputPrompt':
                this.#prompt = String(Array.isArray(data) ? data[0] : data);
                if (this.#phase === 'INPUT') this.#state();
                break;
            case 'mvmPromptChange':
                this.#phase = data.state === 'READY' && data.isIdle !== true ? 'BUSY' : data.state;
                if (this.#phase === 'READY' && this.#connected) this.#startup?.resolve();
                this.#state();
                break;
            case 'text':
                if (data.stream === 1 && this.#dirty) this.#errored = true;
                this.#output(data.text, data.stream);
                break;
            case 'clc':
                this.#output('', 0, true);
                break;
        }
    }

    async maintenance(operation) {
        if (!this.idle) throw new Error('MATLAB 正忙。');
        this.#maintenance = true;
        try {
            return await operation(this.#mvm);
        } finally {
            this.#maintenance = false;
            this.#state();
        }
    }

    submit(code, source = 'terminal') {
        if (typeof code !== 'string' || Buffer.byteLength(code) > 4 * 1024 * 1024) {
            throw new Error('代码为空或超出 4 MiB 限制。');
        }
        const answer = waiting.has(this.#phase) && this.#initialized && source === 'terminal';
        if (!this.idle && !answer) throw new Error('MATLAB 尚未就绪，本次请求未执行。');
        if (answer && (this.#phase === 'PAUSE' || this.#phase === 'MORE')) {
            this.#mvm.resume();
            this.#phase = 'BUSY';
            this.#state();
            return;
        }
        if (!answer && !code.trim()) {
            this.#state();
            return;
        }
        if (!answer) {
            this.#errored = false;
            this.#interrupted = false;
            this.#dirty = true;
            if (this.#first) {
                this.#first = false;
                this.emit('firstExecution', { source });
            }
        }
        this.#pending++;
        this.#phase = 'BUSY';
        this.#prompt = '';
        this.#state();
        this.#mvm.evaluate(code).catch(error => this.#fail(error)).finally(() => {
            this.#pending--;
            this.#lastOutput = Date.now();
            this.#state();
        });
    }

    interrupt() {
        if (!this.#initialized || !this.#dirty || ['CLOSING', 'CLOSED', 'OFFLINE'].includes(this.#phase)) return;
        this.#interrupted = true;
        this.#mvm.interrupt();
    }

    stop() {
        return this.#closing ??= this.#close();
    }

    async #close() {
        clearTimeout(this.#settle);
        this.#startup?.reject(new Error('已取消启动。'));
        this.#phase = 'CLOSING';
        this.#state();
        await this.#mvm.stop();
        if (this.pid) {
            for (let attempts = 0; attempts < 100; attempts++) {
                try {
                    process.kill(this.pid, 0);
                } catch (error) {
                    if (error.code !== 'ESRCH') throw error;
                    this.#phase = 'CLOSED';
                    this.#state();
                    return;
                }
                await delay(100);
            }
            throw new Error('未确认受管计算进程退出。');
        }
        this.#phase = 'CLOSED';
        this.#state();
    }
}
