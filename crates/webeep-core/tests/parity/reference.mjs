// Reference implementation for the differential parity tests.
//
// The functions below are the original WeBeep Sync TypeScript (src/util.ts,
// src/modules/moodle.ts getFileInfos/getDefaultName, src/client/views/MainView.tsx
// readableTime) with only the type annotations removed. They run on Node with the real
// `path` module, so the generated expectations are what the Electron app actually did.
//
// Usage: node reference.mjs <out-dir>
// Writes corpus.json (inputs) and expected.json (outputs of the original code).

import path from "node:path"
import fs from "node:fs"

const posix = path.posix

// ---- src/util.ts --------------------------------------------------------------------
function formatSize(size) {
  const suxs = ["B", "kB", "MB", "GB", "TB"]
  let i = 0
  while (size > 1000 && i < suxs.length - 1) {
    size /= 1000
    i++
  }
  return size.toFixed(1) + suxs[i]
}

function sanitizePath(str) {
  str = str.replace(/[\n\t\r]+/g, " ") // replace invalid white spaces
  str = str.replace(/[:*?"<>|]/g, "_") // remove invalid windows characters
  str = str.replace(/ *\.? *\/ */g, "/") // remove trailing/leading dots and spaces from folders
  str = str.replace(/ *\.? *\\ */g, "\\") // remove trailing/leading dots and spaces from Windows
  return str
}

// ---- src/modules/moodle.ts ----------------------------------------------------------
const EXCLUDED_MODNAMES = ["page", "forum", "url", "wooclap", "choice", "feedback", "label", "lesson"]

function getDefaultName(fullname) {
  const m = fullname.match(/\d+ - (.+) \(.+\)/)
  return m ? m[1] : fullname
}

// getFileInfos without the network call: `contents` is what core_course_get_contents
// returned. `path` is path.posix so the expectations are platform independent.
function getFileInfos(course, contents) {
  const files = []
  for (const contentGroup of contents) {
    for (const module of contentGroup.modules) {
      const { name: modulename, contents, modname } = module
      if (EXCLUDED_MODNAMES.includes(modname)) continue
      if (!contents) continue
      for (const file of contents) {
        if (file.type !== "file") continue
        let { filename, filepath, filesize, fileurl, timecreated, timemodified } = file
        if (modname === "resource" && contents.length === 1) {
          filename = modulename + posix.extname(filename)
        } else {
          filepath = posix.join(modulename, filepath)
        }
        filename = filename.replace(/\//g, "_")
        filename = filename.replace(/\\/g, "_")
        filepath = contentGroup.name.toLowerCase().includes("material")
          ? filepath
          : posix.join(contentGroup.name, filepath)
        filepath = posix.join(course.name, filepath)
        filename = sanitizePath(filename)
        filepath = sanitizePath(filepath)
        let i = 1
        while (files.find(f => f.filepath === filepath && f.filename === filename)) {
          let basename = posix.basename(filename, posix.extname(filename))
          if (i > 1) basename = basename.slice(0, -3 - String(i - 1).length)
          filename = `${basename} (${i})${posix.extname(filename)}`
          i++
        }
        files.push({ coursename: course.name, filename, filepath, filesize, fileurl, timecreated, timemodified })
      }
    }
  }
  return files
}

// ---- src/client/views/MainView.tsx (readableTime, i18n keys instead of strings) -------
function readableTime(lastSynced, now) {
  if (!lastSynced) return ["never"]
  let dt = (now - lastSynced) / 1000
  if (dt < 60) return ["now"]
  dt = Math.floor(dt / 60)
  if (dt < 60) return ["minute", dt]
  dt = Math.floor(dt / 60)
  if (dt < 24) return ["hour", dt]
  dt = Math.floor(dt / 24)
  if (dt < 31) return ["day", dt]
  return ["months"]
}

// ---- corpus -------------------------------------------------------------------------
let seed = 0x5eed
function rand() {
  seed = (seed * 1103515245 + 12345) & 0x7fffffff
  return seed / 0x7fffffff
}
const pick = arr => arr[Math.floor(rand() * arr.length)]

const NAME_PARTS = [
  "Lezione", "lezione 1", "Esercitazione", "slides", "Appunti ", " spazio", "a.b", ".hidden",
  "file.", "..", ".", "dots...", "sub/dir", "back\\slash", "col:on", "star*", "q?", "quote\"",
  "lt<gt>", "pi|pe", "tab\tname", "new\nline", "Analisi Matematica", "È così", "日本語",
  "emoji 📚", "  ", "trail. ", "x", "UPPER", "material", "MATERIALE", "v2.final.pdf",
]
const EXTS = [".pdf", ".zip", ".PDF", ".tar.gz", "", ".", ".md", ".pdf ", ".jpg"]
const PATHS = ["/", "/", "/", "/sub/", "/a/b/", "//double//", "/../up/", "/./here/", "/spaced /", "/trail./", ""]
const SECTIONS = ["Materiali", "Materiale didattico", "Generale", "Week 1", "Lab/Exercises", " Spazi ", "MATERIAL", "..", "Sezione: 2"]
const MODNAMES = ["resource", "resource", "folder", "folder", "assign", "page", "forum", "url", "label", "lesson", "quiz"]
const TYPES = ["file", "file", "file", "url", "content"]

function randomFile() {
  const name = pick(NAME_PARTS) + (rand() < 0.4 ? pick(NAME_PARTS) : "") + pick(EXTS)
  return {
    type: pick(TYPES),
    filename: name,
    filepath: pick(PATHS),
    filesize: Math.floor(rand() * 5e6),
    fileurl: "https://webeep.polimi.it/webservice/pluginfile.php/" + Math.floor(rand() * 1e6),
    timecreated: 1600000000 + Math.floor(rand() * 1e8),
    timemodified: 1600000000 + Math.floor(rand() * 1e8),
  }
}

function randomCourseContents() {
  const sections = []
  const nSections = 1 + Math.floor(rand() * 4)
  for (let s = 0; s < nSections; s++) {
    const modules = []
    const nModules = Math.floor(rand() * 5)
    for (let m = 0; m < nModules; m++) {
      const modname = pick(MODNAMES)
      const nFiles = rand() < 0.15 ? 0 : 1 + Math.floor(rand() * 4)
      const contents = rand() < 0.1 ? undefined : Array.from({ length: nFiles }, randomFile)
      // force duplicate names sometimes
      if (contents && contents.length > 1 && rand() < 0.4) contents[1].filename = contents[0].filename
      const module = { id: m, name: pick(NAME_PARTS) + (rand() < 0.3 ? " " + m : ""), modname }
      if (contents) module.contents = contents
      modules.push(module)
    }
    sections.push({ id: s, name: pick(SECTIONS), modules })
  }
  return sections
}

const corpus = { fileInfos: [], sanitize: [], formatSize: [], defaultName: [], readableTime: [], pathOps: [] }

// hand-written edge cases first, then generated ones
corpus.fileInfos.push({
  course: "Analisi I",
  contents: [{ id: 1, name: "Materiali", modules: [{ id: 1, name: "Dup", modname: "folder", contents: [
    { type: "file", filename: "a.pdf", filepath: "/", filesize: 1, fileurl: "u", timecreated: 1, timemodified: 1 },
    { type: "file", filename: "a.pdf", filepath: "/", filesize: 1, fileurl: "u", timecreated: 1, timemodified: 1 },
    { type: "file", filename: "a.pdf", filepath: "/", filesize: 1, fileurl: "u", timecreated: 1, timemodified: 1 },
    { type: "file", filename: "a (1).pdf", filepath: "/", filesize: 1, fileurl: "u", timecreated: 1, timemodified: 1 },
    { type: "file", filename: ".gitignore", filepath: "/", filesize: 1, fileurl: "u", timecreated: 1, timemodified: 1 },
    { type: "file", filename: ".gitignore", filepath: "/", filesize: 1, fileurl: "u", timecreated: 1, timemodified: 1 },
  ] }] }],
})
for (let i = 0; i < 400; i++) {
  corpus.fileInfos.push({ course: pick(NAME_PARTS) + pick(["", " ", "  x"]), contents: randomCourseContents() })
}

for (const p of NAME_PARTS) for (const q of PATHS) corpus.sanitize.push(p + q + pick(NAME_PARTS))
corpus.sanitize.push("a . / b", "x\\ .\\y", "\r\n\t", "  .  /  ", "")

corpus.formatSize.push(0, 1, 999, 1000, 1001, 1250, 1350, 1750, 999949, 999950, 1e6, 1.25e6, 123456789, 1e12, 1e15, 5e15, 2.5e3, 7.75e9, 0.05, 104857600)
for (let i = 0; i < 300; i++) corpus.formatSize.push(Math.floor(rand() * 10 ** Math.floor(rand() * 13)))

corpus.defaultName.push("054321 - Analisi I (Rossi)", "1 - A (B) (C)", "No pattern", "12 - (x)", "x 1 - Nested - Name (Prof (A))", "", "99 - Fisica Tecnica (Bianchi, Verdi)", "abc - x (y)", "3 -  (z)")
for (let i = 0; i < 100; i++) corpus.defaultName.push(`${Math.floor(rand() * 1e6)} - ${pick(NAME_PARTS)} (${pick(NAME_PARTS)})`)

const NOW = 1_700_000_000_000
corpus.readableTime.push(null, 0, NOW, NOW - 59_999, NOW - 60_000, NOW - 3_599_999, NOW - 3_600_000, NOW - 86_399_999, NOW - 86_400_000, NOW - 86_400_000 * 30.99, NOW - 86_400_000 * 31, NOW + 5000)
for (let i = 0; i < 200; i++) corpus.readableTime.push(NOW - Math.floor(rand() * 86_400_000 * 60))

const SEGMENTS = ["a", ".", "..", "", "b.c", ".d", "e.", "/", "//", "f/", "/g", "x.tar.gz", "..h"]
for (let i = 0; i < 300; i++) {
  const n = 1 + Math.floor(rand() * 4)
  corpus.pathOps.push(Array.from({ length: n }, () => pick(SEGMENTS) + (rand() < 0.5 ? pick(SEGMENTS) : "")))
}

const expected = {
  fileInfos: corpus.fileInfos.map(c => getFileInfos({ name: c.course }, c.contents)),
  sanitize: corpus.sanitize.map(sanitizePath),
  formatSize: corpus.formatSize.map(formatSize),
  defaultName: corpus.defaultName.map(getDefaultName),
  readableTime: corpus.readableTime.map(t => readableTime(t, NOW)),
  pathOps: corpus.pathOps.map(parts => {
    const joined = posix.join(...parts)
    const ext = posix.extname(joined)
    return { join: joined, extname: ext, basename: posix.basename(joined, ext) }
  }),
}

const out = process.argv[2]
fs.mkdirSync(out, { recursive: true })
fs.writeFileSync(path.join(out, "corpus.json"), JSON.stringify({ now: NOW, ...corpus }, null, 1))
fs.writeFileSync(path.join(out, "expected.json"), JSON.stringify(expected, null, 1))
const count = Object.values(corpus).reduce((n, list) => n + list.length, 0)
console.log(`wrote ${count} inputs`)
