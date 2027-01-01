// Build the browser module from the locked library. No npm dependencies.
import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { existsSync, mkdirSync, readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { join } from 'node:path';

process.chdir(fileURLToPath(new URL('../', import.meta.url)));
const version = '0.2.132';
const platforms = {
    win32: ['pc-windows-msvc', 'f3d052c0278859568b04c5e7a23594b8eae7a2f009c7ac5a33299e447ac938b5'],
    linux: ['unknown-linux-musl', 'b541dbefbab6f8aa68dd86bc0f52a3877bd5ef042bc851639616536ead9bc630'],
};
const run = (command, ...args) => execFileSync(command, args, { stdio: 'inherit' });
const target = 'wasm32-unknown-unknown';
const dir = 'target';
const output = join(dir, 'browser');
let cli = process.env.WASM_BINDGEN || 'wasm-bindgen';
if (process.argv.includes('--install')) {
    run('rustup', 'target', 'add', target);
    if (!process.env.WASM_BINDGEN && process.arch === 'x64' && platforms[process.platform]) {
        const [platform, digest] = platforms[process.platform];
        const name = `wasm-bindgen-${version}-x86_64-${platform}`;
        const file = name + '.tar.gz';
        const archive = join(dir, file);
        mkdirSync(dir, { recursive: true });
        if (!existsSync(archive)) {
            run('curl', '-fsSL', '--retry', '3', '-o', archive,
                `https://github.com/wasm-bindgen/wasm-bindgen/releases/download/${version}/${file}`);
        }
        if (createHash('sha256').update(readFileSync(archive)).digest('hex') !== digest) {
            throw Error('Unexpected wasm-bindgen archive digest');
        }
        const exe = 'wasm-bindgen' + (process.platform === 'win32' ? '.exe' : '');
        run('tar', '-xzf', archive, '-C', dir, name + '/' + exe);
        cli = join(dir, name, exe);
    }
}
if (execFileSync(cli, ['--version'], {encoding:'utf8'}).trim() !== 'wasm-bindgen ' + version) {
    throw Error('Expected wasm-bindgen ' + version);
}
run('cargo', 'rustc', '--lib', '--crate-type', 'cdylib', '--locked', '--release', '--target', target, '--target-dir', dir);
run(cli, '--target', 'web', '--out-dir', output, '--out-name', 'dcc',
    join(dir, target, 'release', 'vanaheimr_dcc.wasm'));
