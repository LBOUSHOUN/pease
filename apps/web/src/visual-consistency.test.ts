import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

const source = (name: string) => readFileSync(new URL(name, import.meta.url), "utf8");

describe("cohérence visuelle des interactions métier", () => {
  it("conserve des actions de catégories accessibles et distinguées", () => {
    const phase2 = source("./Phase2.tsx");
    expect(phase2).toContain('className="table-actions"');
    expect(phase2).toContain('className="action-link"');
    expect(phase2).toContain('"danger-text"');
    expect(phase2).toContain('className={`badge ${x.isActive ? "ok" : "off"}`}');
  });

  it("conserve les ventes comme liens navigables de marque", () => {
    expect(source("./Phase3.tsx")).toContain('className="table-link" to={`/sales/${x.id}`}');
    expect(source("./Dashboard.tsx")).toContain('className="table-link" to={`/sales/${sale.id}`}');
  });

  it("conserve Scanner et Caméra comme boutons secondaires", () => {
    const barcode = source("./BarcodeInput.tsx");
    expect(barcode).toContain('aria-label="Scanner"');
    expect(barcode).toContain('aria-label="Scanner le code-barres avec la caméra"');
    expect(barcode.match(/<button type="button" className="secondary"/g)).toHaveLength(3);
  });

  it("garde les options techniques étiquetées et le diagnostic explicitement conditionnel", () => {
    const settings = source("./Phase5.tsx");
    expect(settings).toContain('className="settings-options full"');
    expect(settings).toContain("Code-barres sur reçu");
    expect(settings).toContain("QR sur étiquette");
    expect(settings).toContain("Prix sur étiquette");
    expect(source("./NativeRuntimeDiagnostic.tsx")).toContain("if (!native || !enabled) return null");
  });
});
