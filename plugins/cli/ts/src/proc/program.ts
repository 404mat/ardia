import { statSync } from "node:fs";
import { win32 } from "node:path";

const EXTENSIONS = [".com", ".exe", ".bat", ".cmd"];

function isFile(path: string): boolean {
  return statSync(path, { throwIfNoEntry: false })?.isFile() === true;
}

export function windowsProgram(name: string, search: string = process.env["PATH"] ?? "", exists: (path: string) => boolean = isFile): string | null {
  if (/^\/(?!\/)/u.test(name)) return null;
  if (/[\\/:]/u.test(name)) return name;
  const names = EXTENSIONS.includes(win32.extname(name).toLowerCase()) ? [name] : EXTENSIONS.map((extension) => name + extension);
  for (const entry of search.split(";")) {
    const folder = entry.replace(/^"(.*)"$/u, "$1");
    if (!/^(?:[a-z]:[\\/]|[\\/]{2}[^\\/])/iu.test(folder)) continue;
    const found = names.map((file) => win32.join(folder, file)).find(exists);
    if (found !== undefined) return found;
  }
  return null;
}

export type Launch = { file: string; args: string[]; verbatim: boolean };

const UNQUOTED = /^[\p{L}\p{N}#$*+\-./:?@\\_]+$/u;

function batchArgument(argument: string): string {
  const quote = !UNQUOTED.test(argument) || argument.endsWith("\\");
  const escaped = argument.replace(/(\\*)"/gu, '$1$1""').replace(/[%\r]/gu, "%%cd:~,$&");
  return quote ? `"${escaped.replace(/(\\+)$/u, "$1$1")}"` : escaped;
}

export function windowsLaunch(name: string, args: readonly string[], find: (name: string) => string | null = windowsProgram): Launch | null {
  const file = find(name);
  if (file === null) return null;
  if (!/\.(?:bat|cmd)$/iu.test(file)) return { file, args: [...args], verbatim: false };
  if (file.includes('"') || args.some((argument) => /[\n\0]/u.test(argument))) return null;
  const line = [`"${file}"`, ...args.map(batchArgument)].join(" ");
  const shell = win32.join(process.env["SystemRoot"] || "C:\\Windows", "System32", "cmd.exe");
  return { file: shell, args: ["/e:ON", "/v:OFF", "/d", "/c", `"${line}"`], verbatim: true };
}
