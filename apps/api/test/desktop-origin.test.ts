import { describe, expect, it } from "vitest";
import { isAllowedDesktopOrigin } from "../src/auth.js";

describe("native desktop origin classification", () => {
  it("accepts stable packaged Tauri origins in every profile", () => {
    for (const production of [false, true]) {
      expect(isAllowedDesktopOrigin("http://tauri.localhost", production)).toBe(true);
      expect(isAllowedDesktopOrigin("tauri://localhost", production)).toBe(true);
    }
  });

  it("accepts Vite loopback origins only outside production", () => {
    for (const origin of ["http://127.0.0.1:5173", "http://localhost:5173"]) {
      expect(isAllowedDesktopOrigin(origin, false)).toBe(true);
      expect(isAllowedDesktopOrigin(origin, true)).toBe(false);
    }
  });

  it("rejects spoofed, missing and non-loopback origins", () => {
    for (const origin of [undefined, "https://example.test", "http://192.168.1.5:5173"]) {
      expect(isAllowedDesktopOrigin(origin, false)).toBe(false);
      expect(isAllowedDesktopOrigin(origin, true)).toBe(false);
    }
  });
});
