import assert from "node:assert/strict";
import { test } from "node:test";
import { isOutdatedExecutablePath, isSameExecutablePath } from "./executablePath.ts";

test("paths are compared case-insensitively and ignoring separators", () => {
  assert.equal(
    isSameExecutablePath(String.raw`C:\Apps\Foo\Foo.exe`, "c:/apps/foo/FOO.EXE"),
    true,
  );
  assert.equal(
    isSameExecutablePath(String.raw`\\?\C:\Apps\Foo\Foo.exe`, String.raw`C:\Apps\Foo\Foo.exe`),
    true,
  );
});

test("an executable in a newer version directory matches the older one", () => {
  const old = String.raw`C:\Users\me\scoop\apps\antigravity\2.43.0\Antigravity.exe`;
  const current = String.raw`C:\Users\me\scoop\apps\antigravity\2.43.1\Antigravity.exe`;
  assert.equal(isSameExecutablePath(old, current), true);
  assert.equal(isOutdatedExecutablePath(old, current), true);
  assert.equal(isOutdatedExecutablePath(current, old), true);
  assert.equal(isOutdatedExecutablePath(current, current), false);
});

test("a path through a junction matches the resolved running path", () => {
  const junction = String.raw`C:\Users\me\scoop\apps\antigravity\current\Antigravity.exe`;
  const resolved = String.raw`C:\Users\me\scoop\apps\antigravity\2.43.1\Antigravity.exe`;
  assert.equal(isSameExecutablePath(junction, resolved), true);
  // the junction keeps tracking the active version, it must not be replaced by a fixed version path
  assert.equal(isOutdatedExecutablePath(junction, resolved), false);
});

test("junction alias only applies to versioned directories", () => {
  const junction = String.raw`C:\Users\me\scoop\apps\antigravity\current\Antigravity.exe`;
  assert.equal(isSameExecutablePath(junction, String.raw`C:\Apps\antigravity\Tools\Antigravity.exe`), false);
});

test("versioned directories with prefixes and suffixes are recognized", () => {
  assert.equal(
    isSameExecutablePath(
      String.raw`C:\Users\me\AppData\Local\Discord\app-1.0.9012\Discord.exe`,
      String.raw`C:\Users\me\AppData\Local\Discord\app-1.0.9013\Discord.exe`,
    ),
    true,
  );
  assert.equal(
    isSameExecutablePath(
      String.raw`D:\tools\node-v18.16.0-win-x64\node.exe`,
      String.raw`D:\tools\node-v20.11.0-win-x64\node.exe`,
    ),
    true,
  );
});

test("different executables or different app directories do not match", () => {
  assert.equal(
    isSameExecutablePath(String.raw`C:\Apps\Foo\2.0\Foo.exe`, String.raw`C:\Apps\Foo\2.1\Bar.exe`),
    false,
  );
  assert.equal(
    isSameExecutablePath(String.raw`C:\Apps\Foo\2.0\Foo.exe`, String.raw`C:\Apps\Bar\2.1\Foo.exe`),
    false,
  );
  assert.equal(
    isSameExecutablePath(String.raw`C:\Apps\Foo\1.0\bin\Foo.exe`, String.raw`C:\Apps\Foo\2.0\other\Foo.exe`),
    false,
  );
  assert.equal(isSameExecutablePath(String.raw`C:\Apps\Foo\Foo.exe`, ""), false);
  assert.equal(isSameExecutablePath(null, String.raw`C:\Apps\Foo\Foo.exe`), false);
});
