import hashlib
from pathlib import Path
import sys
import tomllib

root = Path(r'H:\temp\Zed-test')
profile = Path(sys.argv[1]).resolve(strict=True)
case = sys.argv[2]
project = Path(sys.argv[3]).resolve(strict=True)
if (profile.parent != root / 'profiles' or project.parent != root / 'tests'
        or profile.name != project.name or not profile.name.startswith('probe-' + case + '-')):
    raise RuntimeError('拒绝在隔离测试目录之外设置样本。')
plugin = profile / 'extensions/installed/matlab-math'
grant = profile / 'config/plugin-permissions/matlab-math.sha256'
if any(file.is_symlink() or file.is_junction() for file in profile.rglob('*')):
    raise RuntimeError('测试配置不能包含链接。')
manifest = tomllib.loads((plugin / 'extension.toml').read_text(encoding='utf8'))
if manifest['id'] != plugin.name or manifest['zed_math']['service']['program'] != r'D:\nodejs\node.exe':
    raise RuntimeError('插件不匹配。')


def digest():
    paths = {file.relative_to(plugin).as_posix(): file for file in plugin.rglob('*')
             if file.is_file() and file.relative_to(plugin).parts[0] in
             ['extension.toml', 'ui', 'assets', 'backend', 'runtime']}
    result = hashlib.sha256()
    for name, file in sorted(paths.items()):
        checksum = hashlib.sha256(file.read_bytes()).hexdigest()
        result.update(f'{checksum} {name}\n'.encode('ascii'))
    return result.hexdigest()


def inject(file, old, new):
    target = plugin / 'backend' / file
    contents = target.read_text(encoding='utf8')
    if contents.count(old) != 1:
        raise RuntimeError(f'无法隔离故障注入位置 {file}')
    target.write_text(contents.replace(old, new), encoding='utf8', newline='\n')


if digest() != grant.read_text(encoding='ascii'):
    raise RuntimeError('未修改的安装包与授权不一致。')
if case == 'matlab-license':
    inject('mvm.mjs', 'this.#configuration = {',
           "throw new Error('MATLAB 许可不可用（测试注入）。请检查本机许可后重试。');\n"
           "        this.#configuration = {")
elif case == 'matlab-fault':
    inject('manager.mjs', 'switch (message.type) {',
           "switch (message.type) {\n        case 'failure-probe': process.exit(72);")
elif case == 'matlab-missing':
    (plugin / 'runtime/out/index.js').rename(profile / 'missing-entry.js')
elif case == 'matlab-refusal':
    inject('mvm.mjs', 'interrupt() { this.#send',
           'interrupt() { if (!this.skipped) { this.skipped = true; return; } this.#send')
elif case == 'no-grant':
    grant.rename(profile / 'unused.sha256')
if case in ('matlab-refusal', 'matlab-missing', 'matlab-license', 'matlab-fault'):
    grant.write_text(digest(), encoding='ascii')
print('MATLAB package', digest())

start = '#import <Foundation/Foundation.h>\n@implementation Sample\n@end\n' if case == 'objective' else 'x = 0;\n'
(project / 'start_values.m').write_text(start, encoding='utf8')
(project / 'steps.m').write_text(
    '%% 选区测试\nerror("选区上方不应执行")\ny = x.^2;\nerror("选区下方不应执行")\n'
    '\n%% 求平均\nm = mean(y);\n\n%% 后一节\nerror("后一节不应执行")\n', encoding='utf8')
(project / 'still.txt').write_text('test\n', encoding='utf8')
if case in ('matlab-transfer', 'matlab-refusal', 'matlab-transient', 'matlab-windows'):
    other = project.with_name(project.name + '-other')
    other.mkdir()
    (other / 'start_values.m').write_text('markerB=202;\n', encoding='utf8')
    (other / 'browse.txt').write_text('README\n', encoding='utf8')
