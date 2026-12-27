import fs from "node:fs";
import path from "node:path";

export function fileExists(relativePath) {
  return fs.existsSync(path.resolve(process.cwd(), relativePath));
}

export function readTextFile(relativePath) {
  try {
    return fs.readFileSync(path.resolve(process.cwd(), relativePath), "utf8");
  } catch {
    return "";
  }
}
