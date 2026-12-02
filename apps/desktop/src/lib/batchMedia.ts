export const MAX_QUEUE_ITEMS = 25;
export const MAX_CONCURRENT_SCANS = 2;
export const MAX_BROWSER_IMAGE_BYTES = 20 * 1024 * 1024;
export const MAX_BROWSER_FILE_HASH_BYTES = 25 * 1024 * 1024;
export const IMAGE_COMPRESS_THRESHOLD_BYTES = 1_500_000;
export const IMAGE_MAX_DIMENSION = 1600;
const MAX_TEXT_SCAN_BYTES = 64 * 1024;
const MAX_TEXT_CHARS = 20_000;
const MAX_EXTRACTED_URLS = 20;

export type BatchFileKind = "IMAGE" | "PDF" | "TEXT_SCRIPT" | "EXECUTABLE" | "BINARY";

const IMAGE_EXTENSIONS = new Set(["png", "jpg", "jpeg", "webp"]);
const TEXT_SCRIPT_EXTENSIONS = new Set([
  "txt",
  "csv",
  "md",
  "html",
  "htm",
  "eml",
  "json",
  "xml",
  "log",
  "bat",
  "cmd",
  "ps1",
  "vbs",
  "vbe",
  "js",
  "jse",
  "hta",
  "wsf",
]);
const EXECUTABLE_EXTENSIONS = new Set([
  "exe",
  "scr",
  "lnk",
  "bat",
  "cmd",
  "vbs",
  "vbe",
  "js",
  "jse",
  "hta",
  "com",
  "pif",
  "msi",
  "ps1",
  "wsf",
  "jar",
  "apk",
]);
const DECOY_DOC_EXTENSIONS = new Set([
  "pdf",
  "doc",
  "docx",
  "xls",
  "xlsx",
  "ppt",
  "pptx",
  "jpg",
  "jpeg",
  "png",
  "txt",
  "zip",
  "rar",
  "csv",
]);

function getLowerExtension(fileName: string): string {
  const cleaned = fileName.trim().replace(/\.+$/, "");
  const dot = cleaned.lastIndexOf(".");
  if (dot <= 0 || dot >= cleaned.length - 1) return "";
  return cleaned.slice(dot + 1).toLowerCase();
}

export function extractFileNameFromPath(filePath: string): string {
  const normalized = filePath.replace(/\\/g, "/");
  const idx = normalized.lastIndexOf("/");
  return idx >= 0 ? normalized.slice(idx + 1) || filePath : filePath;
}

export function formatFileSize(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes < 0) return "";
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(2)} MB`;
}

export function classifyFileKind(fileName: string, mimeType?: string): BatchFileKind {
  if (mimeType && mimeType.startsWith("image/")) {
    const sub = mimeType.slice("image/".length).toLowerCase();
    if (sub === "png" || sub === "jpeg" || sub === "jpg" || sub === "webp") {
      return "IMAGE";
    }
  }
  const ext = getLowerExtension(fileName);
  if (IMAGE_EXTENSIONS.has(ext)) return "IMAGE";
  if (ext === "pdf") return "PDF";
  if (TEXT_SCRIPT_EXTENSIONS.has(ext)) return "TEXT_SCRIPT";
  if (EXECUTABLE_EXTENSIONS.has(ext)) return "EXECUTABLE";
  return "BINARY";
}

function readBlobAsDataUrl(blob: Blob): Promise<{ dataUrl: string; base64: string }> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => {
      if (typeof reader.result !== "string") {
        reject(new Error("Không đọc được dữ liệu ảnh."));
        return;
      }
      const commaIdx = reader.result.indexOf(",");
      const base64 =
        commaIdx >= 0 ? reader.result.slice(commaIdx + 1) : reader.result;
      resolve({ dataUrl: reader.result, base64 });
    };
    reader.onerror = () => reject(new Error("Không đọc được tệp ảnh."));
    reader.readAsDataURL(blob);
  });
}

async function compressImageWithCanvas(
  blob: Blob,
  maxDim: number,
): Promise<{ dataUrl: string; base64: string } | null> {
  if (
    typeof document === "undefined" ||
    typeof URL === "undefined" ||
    typeof URL.createObjectURL !== "function"
  ) {
    return null;
  }

  const objectUrl = URL.createObjectURL(blob);
  try {
    const img = await new Promise<HTMLImageElement>((resolve, reject) => {
      const el = new Image();
      el.onload = () => resolve(el);
      el.onerror = () => reject(new Error("Canvas image load failed"));
      el.src = objectUrl;
    });

    const srcW = img.naturalWidth || img.width;
    const srcH = img.naturalHeight || img.height;
    if (srcW <= 0 || srcH <= 0) return null;

    const scale = Math.min(1, maxDim / Math.max(srcW, srcH));
    const targetW = Math.max(1, Math.round(srcW * scale));
    const targetH = Math.max(1, Math.round(srcH * scale));

    const canvas = document.createElement("canvas");
    canvas.width = targetW;
    canvas.height = targetH;
    const ctx = canvas.getContext("2d");
    if (!ctx) return null;
    ctx.drawImage(img, 0, 0, targetW, targetH);

    const dataUrl = canvas.toDataURL("image/jpeg", 0.85);
    if (!dataUrl.startsWith("data:image/")) return null;
    const commaIdx = dataUrl.indexOf(",");
    const base64 = commaIdx >= 0 ? dataUrl.slice(commaIdx + 1) : dataUrl;
    return { dataUrl, base64 };
  } catch {
    return null;
  } finally {
    URL.revokeObjectURL(objectUrl);
  }
}

export async function prepareBrowserImage(
  blob: Blob,
): Promise<{ dataUrl: string; base64: string }> {
  if (blob.size > MAX_BROWSER_IMAGE_BYTES) {
    throw new Error("Ảnh vượt quá giới hạn 20 MB.");
  }

  if (blob.size > IMAGE_COMPRESS_THRESHOLD_BYTES) {
    const compressed = await compressImageWithCanvas(blob, IMAGE_MAX_DIMENSION);
    if (compressed && compressed.base64.length <= 7_000_000) {
      return compressed;
    }
  }

  const raw = await readBlobAsDataUrl(blob);
  if (raw.base64.length > 7_000_000) {
    const compressed = await compressImageWithCanvas(blob, 1280);
    if (compressed && compressed.base64.length <= 7_000_000) {
      return compressed;
    }
    throw new Error("Ảnh vượt quá giới hạn 7 MB sau khi mã hóa.");
  }
  return raw;
}

export function detectBrowserDoubleExtension(fileName: string): boolean {
  const cleaned = fileName.trim().replace(/\.+$/, "");
  const parts = cleaned.split(".").filter((p) => p.length > 0);
  if (parts.length < 3) return false;
  const actual = parts[parts.length - 1]?.toLowerCase() ?? "";
  const decoy = parts[parts.length - 2]?.toLowerCase() ?? "";
  return DECOY_DOC_EXTENSIONS.has(decoy) && EXECUTABLE_EXTENSIONS.has(actual);
}

export function hasBrowserUnicodeRlo(fileName: string): boolean {
  return fileName.includes("\u202E") || fileName.includes("\u2067");
}

function detectBrowserMagicSpoof(fileName: string, header: Uint8Array): string | null {
  const ext = getLowerExtension(fileName);
  if (!DECOY_DOC_EXTENSIONS.has(ext)) return null;
  if (header.length >= 2 && header[0] === 0x4d && header[1] === 0x5a) {
    return "Windows PE Executable (MZ)";
  }
  if (
    header.length >= 8 &&
    header[0] === 0x4c &&
    header[1] === 0x00 &&
    header[2] === 0x00 &&
    header[3] === 0x00 &&
    header[4] === 0x01 &&
    header[5] === 0x14 &&
    header[6] === 0x02 &&
    header[7] === 0x00
  ) {
    return "Windows Shortcut (LNK)";
  }
  if (
    header.length >= 4 &&
    header[0] === 0x7f &&
    header[1] === 0x45 &&
    header[2] === 0x4c &&
    header[3] === 0x46
  ) {
    return "ELF Executable";
  }
  return null;
}

function extractHttpUrlsFromText(text: string): string[] {
  const regex = /https?:\/\/[^\s<>()[\]"'`,;]+/gi;
  const matches = text.match(regex) ?? [];
  const seen = new Set<string>();
  const out: string[] = [];
  for (const raw of matches) {
    const cleaned = raw.replace(/[.,;:)\]]+$/, "");
    try {
      const parsed = new URL(cleaned);
      if ((parsed.protocol === "http:" || parsed.protocol === "https:") && !seen.has(cleaned)) {
        seen.add(cleaned);
        out.push(cleaned);
        if (out.length >= MAX_EXTRACTED_URLS) break;
      }
    } catch {
      // Ignore malformed URL match.
    }
  }
  return out;
}

async function computeBrowserSha256(file: File): Promise<string | undefined> {
  if (
    file.size > MAX_BROWSER_FILE_HASH_BYTES ||
    typeof globalThis.crypto === "undefined" ||
    !globalThis.crypto.subtle ||
    typeof file.arrayBuffer !== "function"
  ) {
    return undefined;
  }
  try {
    const buf = await file.arrayBuffer();
    const digest = await globalThis.crypto.subtle.digest("SHA-256", buf);
    const bytes = new Uint8Array(digest);
    return Array.from(bytes)
      .map((b) => b.toString(16).padStart(2, "0"))
      .join("");
  } catch {
    return undefined;
  }
}

export interface BrowserFileInspection {
  fileName: string;
  sha256?: string;
  extractedUrls: string[];
  extractedText?: string;
  isDoubleExtension: boolean;
  spoofedMagicKind?: string;
}

export async function inspectBrowserFileForWebScan(
  file: File,
  sharedNote?: string,
): Promise<BrowserFileInspection> {
  const fileName = file.name.trim().slice(0, 255) || "unknown-file";
  const hasRlo = hasBrowserUnicodeRlo(fileName);
  const doubleExt = detectBrowserDoubleExtension(fileName) || hasRlo;

  let headerBytes = new Uint8Array(0);
  if (typeof file.slice === "function") {
    try {
      const headBuf = await file.slice(0, 8).arrayBuffer();
      headerBytes = new Uint8Array(headBuf);
    } catch {
      headerBytes = new Uint8Array(0);
    }
  }
  const spoofedMagicKind = detectBrowserMagicSpoof(fileName, headerBytes) ?? undefined;
  const isDoubleExtension = doubleExt || Boolean(spoofedMagicKind);

  const sha256 = await computeBrowserSha256(file);
  const ext = getLowerExtension(fileName);

  let fileText = "";
  let extractedUrls: string[] = [];
  if (TEXT_SCRIPT_EXTENSIONS.has(ext) && typeof file.slice === "function") {
    try {
      const sliceBuf = await file.slice(0, MAX_TEXT_SCAN_BYTES).arrayBuffer();
      const rawBytes = new Uint8Array(sliceBuf);
      if (!rawBytes.includes(0)) {
        fileText = new TextDecoder("utf-8", { fatal: false }).decode(rawBytes).trim();
        extractedUrls = extractHttpUrlsFromText(fileText);
      }
    } catch {
      fileText = "";
    }
  }

  const noteTrimmed = sharedNote?.trim() ?? "";
  const extraHeader = spoofedMagicKind
    ? `[Cảnh báo định dạng: Tệp mang tên ${fileName} nhưng header là ${spoofedMagicKind}]`
    : "";
  const parts = [extraHeader, noteTrimmed ? `Ngữ cảnh người dùng: ${noteTrimmed}` : "", fileText].filter(
    (p) => p.length > 0,
  );
  const combinedText = parts.join("\n\n").slice(0, MAX_TEXT_CHARS) || undefined;

  return {
    fileName,
    ...(sha256 ? { sha256 } : {}),
    extractedUrls,
    ...(combinedText ? { extractedText: combinedText } : {}),
    isDoubleExtension,
    ...(spoofedMagicKind ? { spoofedMagicKind } : {}),
  };
}

export type ParsedPastedText =
  | { kind: "URLS"; urls: string[] }
  | { kind: "CHAT_TEXT"; text: string };

export function parsePastedText(raw: string): ParsedPastedText | null {
  const trimmed = raw.trim();
  if (!trimmed) return null;

  const lines = trimmed
    .split(/\r?\n/)
    .map((line) => line.trim())
    .filter((line) => line.length > 0);

  if (lines.length === 0) return null;

  const parsedUrls: string[] = [];
  const seen = new Set<string>();
  let allLinesAreUrls = true;

  for (const line of lines) {
    if (/\s/.test(line)) {
      allLinesAreUrls = false;
      break;
    }
    try {
      const url = new URL(line);
      if (url.protocol !== "http:" && url.protocol !== "https:") {
        allLinesAreUrls = false;
        break;
      }
      if (!seen.has(line)) {
        seen.add(line);
        parsedUrls.push(line);
      }
    } catch {
      allLinesAreUrls = false;
      break;
    }
  }

  if (allLinesAreUrls && parsedUrls.length > 0) {
    return { kind: "URLS", urls: parsedUrls.slice(0, MAX_QUEUE_ITEMS) };
  }

  return { kind: "CHAT_TEXT", text: trimmed.slice(0, MAX_TEXT_CHARS) };
}
