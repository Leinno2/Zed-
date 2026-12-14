import { randomBytes, timingSafeEqual } from 'node:crypto';
import { once } from 'node:events';
import { createConnection, createServer } from 'node:net';
import { createInterface } from 'node:readline';

const limit = 4 * 1024 * 1024;

export function receive(stream, handle, fail) {
    let partial = '';
    stream.setEncoding('utf8');
    stream.on('data', chunk => {
        const lines = (partial + chunk).split('\n');
        partial = lines.pop();
        try {
            if (Buffer.byteLength(partial) > limit * 2) throw new Error('消息过长。');
            for (const line of lines) {
                if (Buffer.byteLength(line) > limit * 2) throw new Error('消息过长。');
                const message = JSON.parse(line);
                if (message?.api !== 1 || typeof message.type !== 'string') throw new Error('消息版本不受支持。');
                handle(message);
            }
        } catch (error) {
            partial = '';
            fail(error);
        }
    });
}

export function send(stream, type, fields = {}) {
    if (stream.writable) stream.write(JSON.stringify({ ...fields, api: 1, type }) + '\n');
}

export async function listen(session, controls = session) {
    const key = randomBytes(32);
    const pipe = '\\\\.\\pipe\\zed-math-' + randomBytes(24).toString('hex');
    let current;
    let acknowledged = 0;
    const clients = new Set();
    const server = createServer(socket => {
        clients.add(socket);
        const timeout = setTimeout(() => socket.destroy(), 4000);
        socket.on('error', () => socket.destroy());
        socket.on('close', () => {
            clearTimeout(timeout);
            clients.delete(socket);
            if (current === socket) current = null;
        });
        receive(socket, message => {
            if (socket.destroyed) return;
            if (current !== socket) {
                if (message.type !== 'attach' || message.session !== session.id ||
                    typeof message.key !== 'string' || !/^[a-f0-9]{64}$/.test(message.key) ||
                    !timingSafeEqual(Buffer.from(message.key, 'hex'), key)) {
                    socket.destroy();
                    return;
                }
                clearTimeout(timeout);
                current?.destroy();
                current = socket;
                const history = session.replay(acknowledged);
                send(socket, 'attached', { session: session.id, truncated: history.truncated });
                for (const event of history.events) send(socket, 'output', event);
                send(socket, 'status', session.status);
                return;
            }
            try {
                switch (message.type) {
                    case 'ack':
                        if (Number.isSafeInteger(message.sequence) && message.sequence <= session.sequence) {
                            acknowledged = Math.max(acknowledged, message.sequence);
                        }
                        break;
                    case 'line':
                        Promise.resolve(controls.submit(message.code, 'terminal')).catch(error => {
                            send(socket, 'failure', { message: error.message });
                            send(socket, 'status', session.status);
                        });
                        break;
                    case 'interrupt':
                        controls.interrupt();
                        break;
                    default:
                        socket.destroy();
                }
            } catch (error) {
                send(socket, 'failure', { message: error.message });
                send(socket, 'status', session.status);
            }
        }, () => socket.destroy());
    });
    server.maxConnections = 8;
    server.listen({ path: pipe, readableAll: false, writableAll: false });
    await once(server, 'listening');
    server.on('error', error => session.emit('failure', error.message));
    for (const event of ['status', 'output', 'failure']) {
        session.on(event, data => {
            if (!current) return;
            if (current.writableLength > limit) {
                current.destroy();
                return;
            }
            send(current, event, event === 'failure' ? { message: data } : data);
        });
    }
    return {
        ticket: JSON.stringify({ session: session.id, pipe, key: key.toString('hex') }),
        close() {
            for (const client of clients) client.destroy();
            server.close();
        },
    };
}

export function connect(ticket, handler, onFailure) {
    const { session, pipe, key } = JSON.parse(ticket);
    if (typeof pipe !== 'string' || !/^\\\\\.\\pipe\\zed-math-[a-f0-9]{48}$/.test(pipe)) {
        throw new Error('无效的本地终端连接。');
    }
    const socket = createConnection(pipe, () => send(socket, 'attach', { session, key }));
    socket.on('error', onFailure);
    receive(socket, message => {
        handler(message);
        if (message.type === 'output') send(socket, 'ack', { sequence: message.sequence });
    }, error => {
        onFailure(error);
        socket.destroy();
    });
    return socket;
}

export function terminal(ticket) {
    let previousPrompt = '';
    let previousPhase = '';
    let canRead = false;
    let disconnected = false;
    const lines = [];
    const input = createInterface({ input: process.stdin, output: process.stdout, terminal: process.stdin.isTTY });
    const print = text => process.stdout.write(String(text).replace(/\r?\n/g, '\n'));
    const next = () => {
        if (!canRead || disconnected) return;
        if (lines.length) {
            const code = lines.shift();
            canRead = false;
            previousPrompt = '';
            send(socket, 'line', { code });
        } else if (previousPrompt) {
            input.setPrompt(previousPrompt);
            input.prompt(true);
        }
    };
    const socket = connect(ticket, message => {
        switch (message.type) {
            case 'attached':
                print(message.truncated ? '部分早期输出已截断。\n' : '已接入 MATLAB 会话。\n');
                break;
            case 'output':
                if (message.clear) print('\x1b[2J\x1b[H');
                else print(message.text);
                break;
            case 'failure':
                print('\n' + message.message + '\n');
                break;
            case 'status': {
                if (message.phase === 'STARTING' && !previousPhase) print('正在连接 MATLAB R2025b…\n');
                if (message.phase === 'BUSY' && !previousPhase) print('正在计算，Ctrl+C 可请求中断。\n');
                if (message.phase === 'OFFLINE' && previousPhase !== message.phase) print('MATLAB 已离线，未完成的结果未知。请手动重新连接。\n');
                previousPhase = message.phase;
                const prompt = message.prompt;
                if (previousPrompt === prompt) break;
                previousPrompt = prompt;
                canRead = prompt !== '';
                next();
                break;
            }
        }
    }, error => print('MATLAB 连接失败。' + error.message + '\n'));
    socket.on('close', () => {
        disconnected = true;
        input.close();
        print('\n已断开 MATLAB 终端。\n');
    });
    input.on('line', line => {
        if (lines.length > 4096) {
            print('待发送行数过多，已停止读取。\n');
            lines.length = 0;
            return;
        }
        lines.push(line);
        next();
    });
    input.on('SIGINT', () => {
        lines.length = 0;
        if (canRead && previousPrompt === '>> ') {
            input.write(null, { ctrl: true, name: 'u' });
            print('^C\n');
            next();
        } else {
            send(socket, 'interrupt');
        }
    });
    input.on('close', () => {
        if (!disconnected) socket.end();
    });
}
