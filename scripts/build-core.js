'use strict';
// A single native binary for Node tests and the Electron main process. The
// release build uses the Windows runner's Rust MSVC toolchain.
const fs = require('node:fs');
const path = require('node:path');
const {spawnSync,execFileSync} = require('node:child_process');
const root = path.resolve(__dirname, '..');
const manifest = path.join(root,'v3/core/Cargo.toml');
const output = path.join(root,'out/native/sproutg.node');
const portable = path.join(root,'out/v3-rust-portable');
const env = {...process.env, CARGO_TARGET_DIR:path.join(root,'v3/core/target')};
if (process.platform === 'win32' && fs.existsSync(path.join(portable,'bin/cargo.exe'))) {
  const bin = path.join(portable,'lib/rustlib/x86_64-pc-windows-gnu/bin');
  env.PATH = [path.join(portable,'bin'),bin,path.join(portable,'mingw64/bin'),path.join(bin,'self-contained'),env.PATH].join(';');
  env.CARGO_HOME = path.join(portable,'cargo-home');
  // napi-build on GNU needs the host export table at link time. Node-API
  // resolves symbols dynamically at runtime. Never ship this linker input.
  env.LIBNODE_PATH = path.join(root,'out/node-link');
  fs.mkdirSync(env.LIBNODE_PATH,{recursive:true});
  const link = path.join(env.LIBNODE_PATH,'libnode.dll');
  const lib = path.join(env.LIBNODE_PATH,'libnode.dll.a');
  if (!fs.existsSync(link) || !fs.existsSync(lib) || fs.statSync(link).size !== fs.statSync(process.execPath).size) {
    fs.copyFileSync(process.execPath,link);
    // Generate the import library from the installed Node host. Feeding
    // a PE executable directly to ld can also import the host resources.
    const opts = {env,windowsHide:true,encoding:'utf8',maxBuffer:32*1024*1024};
    const exports = execFileSync('objdump.exe',['-p',link],opts);
    const symbols = [...exports.matchAll(/\s((?:napi_|node_api_)\w+)\r?$/gm)].map(m=>m[1]);
    if (!symbols.includes('napi_create_string_utf8')) throw Error('Cannot read Node-API exports');
    const def = path.join(env.LIBNODE_PATH,'node.def');
    fs.writeFileSync(def,'LIBRARY node.exe\nEXPORTS\n'+[...new Set(symbols)].join('\n')+'\n');
    execFileSync('dlltool.exe',['-d',def,'-l',lib],opts);
  }
}
function cargo(...args) {
  const r = spawnSync('cargo',[...args,'--manifest-path',manifest],{cwd:root,env,stdio:'inherit',windowsHide:true});
  if (r.error) throw r.error;
  if (r.status !== 0) process.exit(r.status || 1);
}
if (process.argv.includes('--test')) {
  cargo('fmt','--all','--check');
  cargo('test','--locked','--workspace');
}
cargo('build','--locked','--release','-p','sproutg-native');
const binary = {win32:'sproutg_native.dll',darwin:'libsproutg_native.dylib',linux:'libsproutg_native.so'}[process.platform];
const source = path.join(env.CARGO_TARGET_DIR,'release',binary);
fs.mkdirSync(path.dirname(output),{recursive:true});
if (!fs.existsSync(output) || !fs.readFileSync(source).equals(fs.readFileSync(output))) {
  fs.copyFileSync(source,output);
}
const addon = require(output);
if (addon.version() !== require('../package.json').version ||
    JSON.parse(addon.execute('expense','"0,14"')) !== '0.14') {
  throw Error('Rust core version or self-test mismatch');
}
console.log('SproutG Rust '+addon.version()+' | '+process.platform+' '+process.arch);
