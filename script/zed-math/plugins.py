"""Prepare and package the two local Zed Math extensions under H:\\temp\\Zed-test."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import stat
import subprocess
import tempfile
import tomllib
import urllib.request
import zipfile

ROOT = Path(r'H:\temp\Zed-test')
REPO = Path(__file__).resolve().parents[2]
DEPS = ROOT / 'target' / 'matlab-components'
NODE = Path(r'D:\nodejs\node.exe')
MLS = '92533bf8ac1354ed643396dd8c816625da216287'
GRAMMAR = '574dde565caddf8cf44eec7df3cb89eb96053ed7'
RUNTIME_HASH = '5be0c0f84ed252a5440c09849206169eebcc6a38c93b70d6688afb1fae0e52e9'
WASM_HASH = '66393568a0f41e6a5d615a8a07f1aced9e45d3deaf7533c13380431ab3a9f1d4'


def require(condition, message):
    if not condition:
        raise RuntimeError(message)


def checked(path):
    path = path.absolute()
    require(path.is_relative_to(ROOT) and path.resolve().is_relative_to(ROOT), f'越界路径 {path}')
    for folder in [path, *path.parents]:
        if folder.exists():
            require(not folder.lstat().st_file_attributes & stat.FILE_ATTRIBUTE_REPARSE_POINT, f'禁止链接 {folder}')
        if folder == ROOT:
            break
    return path


def sha(data):
    return hashlib.sha256(data).hexdigest()


def digest(entries):
    return sha(''.join(f'{sha(data)} {name}\n' for name, data in sorted(entries.items())).encode('ascii'))


def collect(directory, names):
    files = {}
    for name in names:
        source = checked(directory / name)
        require(source.exists(), f'缺少 {source}')
        for path in source.rglob('*') if source.is_dir() else [source]:
            if checked(path).is_file():
                files[path.relative_to(directory).as_posix()] = path.read_bytes()
    return files


def unpack(folder, repository, revision, filename, checksum):
    archive = checked(ROOT / 'cache' / 'downloads' / filename)
    if not archive.exists():
        with urllib.request.urlopen(f'https://codeload.github.com/{repository}/zip/{revision}', timeout=90) as response:
            contents = response.read()
        require(sha(contents) == checksum, f'下载校验失败 {filename}')
        archive.write_bytes(contents)
    require(sha(archive.read_bytes()) == checksum, f'归档校验失败 {filename}')
    with zipfile.ZipFile(archive) as package:
        package.extractall(folder)
    return checked(folder / (repository.split('/')[-1] + '-' + revision))


def verify_components(folder):
    require(digest(collect(folder, ['runtime'])) == RUNTIME_HASH, '运行时内容不符，请核对锁定的 MLS 与 Node 依赖')
    require(sha(checked(folder / 'grammars' / 'matlab.wasm').read_bytes()) == WASM_HASH, 'MATLAB 语法文件不符')


def prepare():
    checked(DEPS)
    if DEPS.exists():
        verify_components(DEPS)
        return
    work = Path(tempfile.mkdtemp(prefix='components-', dir=checked(ROOT / 'target')))
    output = work / 'output'
    mls = unpack(work, 'mathworks/MATLAB-language-server', MLS, 'mls.zip',
                 '4aa95b01e69b19b690ade95573de29bf941b00be01fc4766bf6f3c9e266270c5')
    grammar = unpack(work, 'acristoffers/tree-sitter-matlab', GRAMMAR, 'tree-sitter-matlab.zip',
                     'fa89fb57dcb38989d0fa28dc91e2c970ea344cc880ae514a6d80d2258ccabe75')
    print('锁定的源文件已校验，构建本机 MATLAB 配套组件。', flush=True)
    npm = [NODE, NODE.parent / 'node_modules/npm/bin/npm-cli.js']
    subprocess.run([*npm, 'ci', '--ignore-scripts', '--prefer-offline', '--no-audit', '--no-fund'], cwd=mls, check=True)
    subprocess.run([*npm, 'run', 'package'], cwd=mls, check=True)
    runtime = output / 'runtime'
    (runtime / 'out').mkdir(parents=True)
    for name in ['index.js', '460.index.js', 'index.js.LICENSE.txt']:
        shutil.copyfile(mls / 'out' / name, runtime / 'out' / name)
    shutil.copyfile(mls / 'LICENSE', runtime / 'LICENSE')
    shutil.copytree(mls / 'matlab', runtime / 'matlab')
    needed = {'chokidar'}
    while needed:
        name = needed.pop()
        require(re.fullmatch('[a-z0-9-]+', name), f'无效模块名 {name}')
        module = checked(mls / 'node_modules' / name)
        destination = runtime / 'node_modules' / name
        if destination.exists():
            continue
        shutil.copytree(module, destination)
        dependencies = json.loads((module / 'package.json').read_bytes()).get('dependencies', {})
        needed.update(key for key in dependencies if not (module / 'node_modules' / key).exists())
    source = grammar / 'src'
    (output / 'grammars').mkdir()
    compiler = checked(ROOT / 'tools/wasi-sdk-34.0-x86_64-windows/bin/clang.exe')
    subprocess.run([compiler, '-fPIC', '-shared', '-Os', '-Wl,--export=tree_sitter_matlab',
                    '-Wl,--max-memory=4294967296', '-o', output / 'grammars/matlab.wasm',
                    '-I', source, source / 'parser.c', source / 'scanner.c'], cwd=work, check=True)
    verify_components(output)
    output.rename(DEPS)
    print('运行时与语法摘要已通过。')


def check_environment():
    checked(REPO)
    for key in ['TEMP', 'TMP', 'USERPROFILE', 'APPDATA', 'LOCALAPPDATA', 'npm_config_cache', 'NODE_COMPILE_CACHE']:
        checked(Path(os.environ[key]))
    require(os.name == 'nt' and os.environ['PROCESSOR_ARCHITECTURE'] == 'AMD64', '仅在本机 Windows x64 运行')


def package(name, destination):
    source = REPO / 'extensions' / name
    files = collect(source, ['extension.toml', 'assets', 'ui'])
    manifest = tomllib.loads(files['extension.toml'].decode())
    kind, version = manifest['id'], manifest['version']
    require(kind == name.replace('_', '-') and re.fullmatch(r'\d+\.\d+\.\d+', version), '清单标识或版本无效')
    grant = ''
    if name == 'matlab_math':
        prepare()
        files.update(collect(source, ['backend']))
        files.update(collect(DEPS, ['runtime']))
        grant = digest(files)
        files.update(collect(DEPS, ['grammars']))
        files.update(collect(source, ['languages', 'licenses']))
    archive = destination / f'{kind}-{version}.zip'
    with zipfile.ZipFile(archive, 'x') as zipped:
        for relative, contents in sorted(files.items()):
            entry = zipfile.ZipInfo(relative, (2026, 12, 14, 0, 0, 0))
            zipped.writestr(entry, contents, compress_type=zipfile.ZIP_DEFLATED, compresslevel=9)
    checksum = sha(archive.read_bytes())
    with zipfile.ZipFile(archive) as zipped:
        require(zipped.testzip() is None and all(zipped.read(item) == data for item, data in files.items()),
                f'归档内容不一致 {kind}')
    template = Path(__file__).with_name('install.ps1.in').read_text(encoding='utf-8')
    installer = template.replace('@ID@', kind).replace('@ZIP@', archive.name)
    installer = installer.replace('@ARCHIVE@', checksum).replace('@PERMISSION@', grant)
    script = destination / f'Install-{kind}.ps1'
    script.write_text(installer, encoding='utf-8', newline='\r\n')
    return dict(id=kind, version=version, files=len(files), zip=archive.name, sha256=checksum,
                installer=script.name, installer_sha256=sha(script.read_bytes()), service_grant=grant or None)


def main():
    check_environment()
    parser = argparse.ArgumentParser()
    parser.add_argument('--output', help='在 release 下新建的目录名。省略时只准备依赖。')
    options = parser.parse_args()
    if not options.output:
        prepare()
        return
    require(re.fullmatch(r'[A-Za-z0-9][A-Za-z0-9_-]{0,89}', options.output), '请指定简单目录名')
    destination = checked(ROOT / 'release' / options.output)
    destination.mkdir()
    packages = [package(name, destination) for name in ['canvas_demo', 'matlab_math']]
    report = json.dumps(dict(plugins=packages, mls=MLS, tree_sitter_matlab=GRAMMAR,
                             runtime_sha256=RUNTIME_HASH, grammar_sha256=WASM_HASH), indent=2)
    (destination / 'plugins.json').write_text(report + '\n', encoding='utf-8')
    print(report)


if __name__ == '__main__':
    main()