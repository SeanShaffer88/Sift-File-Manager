// Fetch the bge-small model into Sift's model cache, once.
//
//   npm run fetch-model            into models/bge-small-en-v1.5 beside Sift
//   SIFT_MODELS=D:\cache npm run fetch-model
//
// This is the one part of Sift that contacts the network, and only when a
// person runs it: Sift itself never does. It downloads two files from Hugging
// Face at a pinned revision (server/lib/bge.mjs, BGE_FILES), checks each
// against its pinned checksum before it is kept, and writes it in place only
// then. A file that is already there and right is not downloaded again.
//
// Semantic search with it also needs onnxruntime-node: npm install
// onnxruntime-node. And, for a large index, sqlite-vec: npm install sqlite-vec.
// Both are optional; without them Sift uses its built-in encoder and scan.
import fs from 'node:fs';
import path from 'node:path';
import { BGE_FILES, bgeDir, checkFile, ortAvailable } from '../server/lib/bge.mjs';

const dir = bgeDir();
fs.mkdirSync(dir, { recursive: true });
console.log(`bge-small-en-v1.5 → ${dir}`);
console.log(`from huggingface.co/${BGE_FILES.repo}, revision ${BGE_FILES.revision.slice(0, 12)}…`);

let failed = false;
for (const f of BGE_FILES.files) {
  const target = path.join(dir, f.name);
  if (fs.existsSync(target) && !checkFile(fs.readFileSync(target), f)) {
    console.log(`  ${f.name}: already here, and right`);
    continue;
  }
  const url = `https://huggingface.co/${BGE_FILES.repo}/resolve/${BGE_FILES.revision}/${f.remote}`;
  process.stdout.write(`  ${f.name}: downloading ${(f.size / 1048576).toFixed(1)} MB… `);
  let buf;
  try {
    const res = await fetch(url, { redirect: 'follow' });
    if (!res.ok) throw new Error(`HTTP ${res.status}`);
    buf = Buffer.from(await res.arrayBuffer());
  } catch (e) {
    console.log(`failed: ${e.message}`);
    failed = true;
    continue;
  }
  const wrong = checkFile(buf, f);
  if (wrong) {
    console.log(`refused: ${wrong}. Nothing was kept.`);
    failed = true;
    continue;
  }
  const tmp = `${target}.part`;
  fs.writeFileSync(tmp, buf);
  fs.renameSync(tmp, target);
  console.log('checked, and kept');
}

if (failed) {
  console.log('\nNot complete: Sift goes on with its built-in encoder until it is.');
  process.exit(1);
}
console.log('\nThe model is here.');
console.log(
  ortAvailable()
    ? 'onnxruntime-node is installed: Sift will use bge-small next time it starts, and rebuild its index with it.'
    : 'Now: npm install onnxruntime-node — then Sift uses bge-small next time it starts, and rebuilds its index with it.'
);
