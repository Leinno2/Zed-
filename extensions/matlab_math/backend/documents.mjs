import { readFile, realpath, stat } from 'node:fs/promises';
import path from 'node:path';
import { TextDecoder } from 'node:util';

const helper = path.join(import.meta.dirname, 'matlab', '+zedmath');
const utf8 = new TextDecoder('utf-8', { fatal: true });

export function samePath(first, second) {
    return typeof first === 'string' && typeof second === 'string' &&
        path.normalize(first).toLowerCase() === path.normalize(second).toLowerCase();
}

export function contains(root, folder) {
    const relative = path.relative(root, folder);
    return relative !== '..' && !relative.startsWith('..\\') && !path.isAbsolute(relative);
}

export function validatePath(file) {
    if (typeof file !== 'string' || !/^[a-z]:[\\/]/i.test(file) || /[;\0\r\n]/.test(file) ||
        file.slice(2).includes(':') || path.extname(file).toLowerCase() !== '.m') {
        throw new Error('请选择本地 MATLAB .m 文件，路径不能包含分号。');
    }
    return path.normalize(file);
}

export async function invoke(mvm, name, ...args) {
    const qualified = 'zedmath.' + name;
    const actual = await mvm.call('which', 1, [qualified]);
    if (!samePath(actual, path.join(helper, name + '.m'))) {
        throw new Error('找不到配套函数或存在同名遮挡。请检查 MATLAB 路径后重试。');
    }
    return JSON.parse(await mvm.call(qualified, 1, args));
}

export function searchScope(folder) {
    const { root } = path.parse(folder);
    let directory = root;
    for (const part of folder.slice(root.length).split(path.sep)) {
        if (/^(?:[+@]|private$|resources$)/i.test(part)) {
            return { directory, recursive: false };
        }
        directory = path.join(directory, part);
    }
    if (directory === root) throw new Error('请在具体的项目目录中打开文件，不能把整个磁盘加入搜索路径。');
    return { directory, recursive: true };
}

export class Directory {
    root;
    folder;
    revision = 0;
    #tracked = { owned: [], anchor: '' };

    async sync(mvm, file) {
        let filename;
        try {
            filename = await realpath(validatePath(file));
            if (!(await stat(filename)).isFile()) throw new Error('活动文档已不是普通文件。');
            if (!samePath(file, filename)) throw new Error('活动文件实际位置发生变化，请通过真实路径重新打开。');
        } catch (error) {
            const reason = error.code === 'ENOENT' ? '活动文件已移动或删除。' :
                ['EPERM', 'EACCES'].includes(error.code) ? '无权访问活动文件。' : error.message;
            const actual = await mvm.call('pwd', 1);
            throw new Error(reason + ' MATLAB 当前目录为 ' + actual + '。请重新打开有效的本地文件。');
        }
        const target = path.dirname(filename);
        const root = this.root && contains(this.root, target) ? this.root : target;
        const scope = searchScope(root);
        const state = await invoke(mvm, 'synchronize', target, scope.directory, JSON.stringify({
            ...this.#tracked, recursive: scope.recursive,
        }));
        if (!samePath(state.folder, target)) throw new Error('无法确认 MATLAB 当前目录，已停止执行。');
        this.#tracked = state;
        this.root = root;
        this.folder = state.folder;
        this.revision++;
    }
}

function hasStatements(code) {
    let block = 0;
    for (const text of code.split('\n')) {
        const line = text.trim();
        if (line === '%{') block++;
        else if (line === '%}') block = Math.max(0, block - 1);
        else if (!block && line && !line.startsWith('%')) return true;
    }
    return false;
}

function validateRange(data, size) {
    if (![data.start, data.end, data.cursor].every(index => Number.isSafeInteger(index) && index >= 0 && index <= size)
        || data.start > data.end) {
        throw new Error('文档位置已失效，请重新选择。');
    }
}

export async function verifySaved(data) {
    const file = validatePath(data.path);
    if (typeof data.text !== 'string' || data.text.includes('\0') || Buffer.byteLength(data.text) > 4 * 1024 * 1024) {
        throw new Error('源文件无效或超过 4 MiB 限制。');
    }
    if ((await stat(file)).size > 8 * 1024 * 1024) throw new Error('磁盘版本与保存快照不符。');
    const disk = utf8.decode(await readFile(file)).replace(/\r\n?/g, '\n');
    if (disk !== data.text || !samePath(await realpath(file), file)) {
        throw new Error('保存后磁盘内容或文件位置已改变，已取消本次运行。');
    }
}

export async function prepare(mvm, data) {
    await verifySaved(data);
    const text = Buffer.from(data.text);
    validateRange(data, text.length);
    let code;
    if (data.command === 'run-selection') {
        if (data.selections !== 1 || data.start === data.end) throw new Error('请先选中一段 MATLAB 代码。');
        code = utf8.decode(text.subarray(data.start, data.end));
    } else {
        const info = await invoke(mvm, 'document', data.path, data.text);
        if (data.command === 'run-script') {
            if (!info.script || !info.valid) throw new Error('当前文件不是可直接运行的脚本。');
            if (!info.runnerValid) throw new Error('MATLAB 的 run 被遮挡，已取消本次运行。');
            if (!samePath(data.path, info.resolution)) {
                throw new Error('脚本名无效或被遮挡。\n目标 ' + data.path + '\n实际 ' + (info.resolution || '未找到'));
            }
            if (!hasStatements(data.text)) throw new Error('脚本中没有可执行语句。');
            code = "run('" + data.path.replaceAll("'", "''") + "');";
        } else if (data.command === 'run-section') {
            if (data.selections !== 1 || !info.valid) throw new Error('无法确认唯一的 MATLAB 代码节。');
            const line = utf8.decode(text.subarray(0, data.cursor)).split('\n').length;
            const lines = data.text.split('\n');
            if (info.starts.length === 0) code = data.text;
            else {
                const section = info.starts.findLastIndex(start => start <= line);
                const end = info.ends[section];
                if (!Number.isSafeInteger(end) || (line > end && !(line === lines.length && !lines.at(-1)))) {
                    throw new Error('无法确认当前节的边界。');
                }
                code = lines.slice(info.starts[section] - 1, end).join('\n');
            }
        } else {
            throw new Error('不支持此文档命令。');
        }
    }
    if (!hasStatements(code)) throw new Error('选区或代码节内没有可执行语句。');
    return code;
}