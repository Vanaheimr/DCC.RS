// Build the browser module from the locked library. No npm dependencies.
import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { existsSync, mkdirSync, readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { join } from 'node:path';

process.chdir(fileURLToPath(new URL('../', import.meta.url)));
const version = '0.2.131';
const platforms = {
    win32: ['pc-windows-msvc', '35616827d8492f35aaca103a83ef0fe8a8f6b09b0f3996b892a79b80e5aebae2'],
    linux: ['unknown-linux-musl', '98086fb6ceb07d67906c476c7d1ea86fa1a0c6b8ccf5d1023acdaf7088fec862'],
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
