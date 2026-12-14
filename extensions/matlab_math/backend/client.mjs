import { terminal } from './terminal.mjs';

const ticket = process.env.ZED_PLUGIN_TERMINAL;
delete process.env.ZED_PLUGIN_TERMINAL;
if (!ticket) {
    console.error('请从 Zed Math 打开 MATLAB 终端。');
    process.exitCode = 1;
} else {
    terminal(ticket);
}