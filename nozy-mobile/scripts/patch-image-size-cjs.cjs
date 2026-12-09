/**
 * Metro 0.81 calls `require("image-size")(pathOrBuffer)`.
 * image-size 2.0.3 (the release that fixes GHSA-w3rx-r6r6-pgpr and
 * GHSA-5p2g-fcmc-qvqq) only exposes a named CJS export and only accepts
 * bytes. A file path makes TextDecoder throw while measuring assets.
 * Restore the callable export and read the file when Metro passes a path.
 */
const fs = require("fs");
const path = require("path");

const file = path.join(__dirname, "..", "node_modules", "image-size", "dist", "cjs", "index.js");
if (!fs.existsSync(file)) {
  process.exit(0);
}

const marker = "/* nozy: callable image-size export */";
const source = fs.readFileSync(file, "utf8");
if (source.includes(marker)) {
  process.exit(0);
}

fs.appendFileSync(
  file,
  `\n${marker}\n` +
    'const nozyFs = require("fs");\n' +
    "const nozyImageSize = exports.imageSize;\n" +
    "function nozyImageSizeCompat(input) {\n" +
    '  if (typeof input === "string") input = nozyFs.readFileSync(input);\n' +
    "  return nozyImageSize(input);\n" +
    "}\n" +
    "module.exports = nozyImageSizeCompat;\n" +
    "module.exports.imageSize = nozyImageSizeCompat;\n" +
    "module.exports.default = nozyImageSizeCompat;\n" +
    "module.exports.types = exports.types;\n" +
    "module.exports.disableTypes = exports.disableTypes;\n"
);
