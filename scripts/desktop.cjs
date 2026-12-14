'use strict';
// Reuse the product GUID and NSIS update format. Only the Rust executable and,
// for the Windows GNU toolchain, Microsoft's WebView2 loader enter win-unpacked.
const fs=require('node:fs');
const path=require('node:path');
const assert=require('node:assert/strict');
const {spawnSync}=require('node:child_process');
const root=path.resolve(__dirname,'..');
const env={...process.env};
const portable=path.join(root,'out/v3-rust-portable');
if(fs.existsSync(path.join(portable,'bin/cargo.exe'))){
  const bin=path.join(portable,'lib/rustlib/x86_64-pc-windows-gnu/bin');
  env.PATH=[path.join(root,'out/tauri-rc'),path.join(portable,'bin'),bin,path.join(portable,'mingw64/bin'),path.join(bin,'self-contained'),env.PATH].join(';');
  env.CARGO_HOME=path.join(portable,'cargo-home');
}
env.CARGO_TARGET_DIR=path.resolve(root,env.CARGO_TARGET_DIR||'src-tauri/target');
const mode=process.argv[2];
const manifest=path.join(root,'src-tauri/Cargo.toml');
const config=require('../src-tauri/tauri.conf.json');
const pkg=require('../package.json');
assert.equal(config.version,pkg.version);
assert.equal(config.productName,pkg.productName);
assert.equal(fs.readFileSync(manifest,'utf8').match(/^version = "([^"]+)"/m)[1],pkg.version);
function exec(command,args){
  const r=spawnSync(command,args,{cwd:root,env,stdio:'inherit',windowsHide:true});
  if(r.error)throw r.error;
  if(r.status!==0)process.exit(r.status||1);
}
function cargo(...args){exec('cargo',[...args,'--manifest-path',manifest]);}
if(mode==='test'){
  cargo('fmt','--all','--check');
  cargo('test','--locked');
} else if(mode==='run'){
  cargo('run','--locked');
} else if(mode==='build'||mode==='package'){
  delete env.SPROUTG_TEST_INDEX;
  cargo('build','--release','--locked');
  const flag=process.argv.find(arg=>arg.startsWith('--config.directories.output='));
  const out=path.resolve(root,flag?flag.split('=')[1]:'dist');
  const target=path.join(out,'win-unpacked');
  fs.mkdirSync(target,{recursive:true});
  const files=['SproutG.exe','WebView2Loader.dll'];
  const names=fs.readdirSync(target);
  if(names.some(file=>!files.includes(file)))throw Error('Choose a clean output folder for the Tauri package: '+target);
  for(const name of files){
    const from=path.join(env.CARGO_TARGET_DIR,'release',name);
    const dest=path.join(target,name);
    if(!fs.existsSync(from)&&name==='WebView2Loader.dll'&&!names.includes(name))continue;
    fs.copyFileSync(from,dest);
  }
  assert(!fs.existsSync(path.join(root,'src-tauri/ui/testing/service.html')));
  console.log('Tauri '+pkg.version+': '+fs.readdirSync(target).join(', '));
  if(mode==='package'){
    const cli=path.join(path.dirname(require.resolve('electron-builder/package.json')),'cli.js');
    exec(process.execPath,[cli,'--win','nsis','--x64','--prepackaged',target,'--publish','never','--config.directories.output='+out]);
  }
}else throw Error('Expected build, package, test or run');
