#!/usr/bin/env node
import { readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const __dirname = dirname(fileURLToPath(import.meta.url));
const iconsDir = join(__dirname, "..", "src-tauri", "icons");

const png = readFileSync(join(iconsDir, "32x32.png"));
const widthByte = 32 === 256 ? 0 : 32;
const heightByte = 32 === 256 ? 0 : 32;

const header = Buffer.alloc(6);
header.writeUInt16LE(0, 0);
header.writeUInt16LE(1, 2);
header.writeUInt16LE(1, 4);

const entry = Buffer.alloc(16);
entry[0] = widthByte;
entry[1] = heightByte;
entry[2] = 0;
entry[3] = 0;
entry.writeUInt16LE(1, 4);
entry.writeUInt16LE(32, 6);
entry.writeUInt32LE(png.length, 8);
entry.writeUInt32LE(6 + 16, 12);

writeFileSync(join(iconsDir, "icon.ico"), Buffer.concat([header, entry, png]));
console.log("wrote icon.ico");
