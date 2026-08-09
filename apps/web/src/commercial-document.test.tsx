/* @vitest-environment jsdom */
import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { readFileSync } from "node:fs";
import { CommercialDocument, formatMadCents } from "./CommercialDocument";
import { amountInFrenchWords } from "./amount-in-words";

afterEach(cleanup);

const lines = (count: number) => Array.from({ length: count }, (_, index) => ({
  id: index,
  reference: index === 0 ? "001234567890" : null,
  designation: index === 1 ? "كتاب باللغة العربية — Manuel français" : `Produit ${index + 1}`,
  quantity: 1,
  unitPriceCents: 12345,
  amountCents: 12345,
}));

function renderDocument(count: number) {
  return render(<CommercialDocument type="FACTURE" number="V-001" date="2026-08-08T10:00:00Z"
    company={{ name: "Double Library", phone: "0600000000" }}
    party={{ label: "Client", name: "Client test" }} workerName="Yassin"
    lines={lines(count)} totals={[{ label: "Total", cents: count * 12345, emphasis: true }]}
    finalTotalCents={count * 12345} thankYouText="Double Library vous remercie pour votre confiance." />);
}

describe("CommercialDocument A4", () => {
  for (const count of [1, 5, 10, 15, 22]) {
    it(`renders every line for ${count} item(s)`, () => {
      const { container } = renderDocument(count);
      expect(container.querySelectorAll("tbody tr")).toHaveLength(count);
      expect(container.querySelector(".commercial-document")?.classList.contains(count >= 16 ? "density-large" : count >= 9 ? "density-medium" : "density-small")).toBe(true);
    });
  }

  it("shows the Double Library identity, customer heading and customer thank-you", () => {
    renderDocument(1);
    expect(screen.getByText("Double Library")).toBeTruthy();
    expect(screen.getByRole("heading", { name: "FACTURE" })).toBeTruthy();
    expect(screen.getByRole("heading", { name: "Client" })).toBeTruthy();
    expect(screen.getByText("Double Library vous remercie pour votre confiance.")).toBeTruthy();
  });

  it("omits customer marketing from supplier documents", () => {
    render(<CommercialDocument type="BON D’ACHAT" number="A-1" date="2026-08-08"
      company={{ name: "Double Library" }} party={{ label: "Fournisseur", name: "Papeterie test" }}
      lines={lines(1)} totals={[{ label: "Total", cents: 12345 }]} finalTotalCents={12345} />);
    expect(screen.getByRole("heading", { name: "Fournisseur" })).toBeTruthy();
    expect(screen.queryByText(/remercie pour votre confiance/i)).toBeNull();
  });

  it("renders an optional logo without requiring one", () => {
    const { rerender } = render(<CommercialDocument type="FACTURE" number="V-1" date="2026-08-08"
      logoSrc="data:image/png;base64,AA==" lines={lines(1)} totals={[]} finalTotalCents={0} />);
    expect(document.querySelector(".commercial-logo")).toBeTruthy();
    rerender(<CommercialDocument type="FACTURE" number="V-1" date="2026-08-08" lines={lines(1)} totals={[]} finalTotalCents={0} />);
    expect(document.querySelector(".commercial-logo")).toBeNull();
  });

  it("reserves no signature section by default and enables each signature independently", () => {
    const { container, rerender } = render(<CommercialDocument type="FACTURE" number="V-1" date="2026-08-08"
      party={{ label: "Client" }} lines={lines(1)} totals={[]} finalTotalCents={0} />);
    expect(container.querySelector(".commercial-signatures")).toBeNull();
    rerender(<CommercialDocument type="FACTURE" number="V-1" date="2026-08-08" party={{ label: "Client" }}
      lines={lines(1)} totals={[]} finalTotalCents={0} showCustomerSignature />);
    expect(screen.getByText("Signature client")).toBeTruthy();
    expect(screen.queryByText("Signature / Cachet")).toBeNull();
    rerender(<CommercialDocument type="FACTURE" number="V-1" date="2026-08-08" party={{ label: "Client" }}
      lines={lines(1)} totals={[]} finalTotalCents={0} showStampSignature />);
    expect(screen.queryByText("Signature client")).toBeNull();
    expect(screen.getByText("Signature / Cachet")).toBeTruthy();
  });

  it("renders custom thank-you as plain text and omits it when disabled", () => {
    const { rerender } = render(<CommercialDocument type="FACTURE" number="V-1" date="2026-08-08" party={{ label: "Client" }}
      lines={lines(1)} totals={[]} finalTotalCents={0} thankYouText={'Merci <b>sans HTML</b>'} />);
    expect(screen.getByText("Merci <b>sans HTML</b>")).toBeTruthy();
    expect(document.querySelector(".commercial-thanks b")).toBeNull();
    rerender(<CommercialDocument type="FACTURE" number="V-1" date="2026-08-08" party={{ label: "Client" }}
      lines={lines(1)} totals={[]} finalTotalCents={0} thankYouText={null} />);
    expect(document.querySelector(".commercial-thanks")).toBeNull();
  });

  it("preserves mixed-language text and leading-zero references", () => {
    renderDocument(2);
    expect(screen.getByText("001234567890")).toBeTruthy();
    expect(screen.getByText("كتاب باللغة العربية — Manuel français").getAttribute("dir")).toBe("auto");
  });

  it("omits unused columns, empty party fields and empty contact footer", () => {
    const { container } = render(<CommercialDocument type="AVOIR" number="R-1" date="2026-08-08" lines={[{ id: 1, designation: "Livre", quantity: 1, amountCents: 100 }]}
      totals={[{ label: "Total", cents: 100 }]} finalTotalCents={100} party={{ label: "Client" }} />);
    expect(screen.queryByRole("columnheader", { name: "Référence" })).toBeNull();
    expect(screen.queryByRole("columnheader", { name: "P.U." })).toBeNull();
    expect(screen.queryByText("Téléphone")).toBeNull();
    expect(container.querySelector(".commercial-footer-contact")).toBeNull();
    expect(screen.queryByText(/remercie pour votre confiance/i)).toBeNull();
  });

  it("uses authoritative totals and Moroccan formatting", () => {
    renderDocument(1);
    expect(screen.getAllByText(formatMadCents(12345)).length).toBeGreaterThan(0);
    expect(formatMadCents(565338)).toMatch(/5[\s\u00a0\u202f]653,38 MAD/);
    expect(amountInFrenchWords(0)).toBe("zéro dirham");
    expect(amountInFrenchWords(101)).toBe("un dirham et un centime");
  });

  it("keeps totals in the right column and amount in words full-width", () => {
    const { container } = renderDocument(1);
    expect(container.querySelector(".commercial-settlement > .commercial-summary > .commercial-totals")).toBeTruthy();
    expect(container.querySelector(".commercial-words")?.getAttribute("dir")).toBe("auto");
    const css = readFileSync(`${process.cwd()}/src/style.css`, "utf8");
    expect(css).toMatch(/\.commercial-totals\s*\{[^}]*grid-column:\s*2/);
    expect(css).toMatch(/\.commercial-summary\s*\{[^}]*minmax\(66mm, 40%\)/);
    expect(css).toMatch(/\.commercial-words\s*\{[^}]*width:\s*100%/);
  });

  it("excludes diagnostics and preview controls from print and preview paper", () => {
    const css = readFileSync(`${process.cwd()}/src/style.css`, "utf8");
    expect(css).toContain("body:has(.print-sheet) .native-runtime-diagnostic { display: none !important; }");
    expect(css).toMatch(/@media print\s*\{[^}]*\.native-runtime-diagnostic,[\s\S]*?\.print-preview-controls/);
  });

  it("contains premium tokens, A4 pagination, isolation and thermal rules", () => {
    const css = readFileSync(`${process.cwd()}/src/style.css`, "utf8");
    expect(css).toContain("--control-height-md: 40px");
    expect(css).toContain("--shadow-menu:");
    expect(css).toContain("@page commercial-a4 { size: A4 portrait; margin: 8mm 9mm; }");
    expect(css).toMatch(/commercial-table thead\s*\{\s*display: table-header-group/);
    expect(css).toMatch(/commercial-table tr\s*\{[^}]*break-inside: avoid/);
    expect(css).toMatch(/commercial-summary[^}]*break-inside: avoid/);
    expect(css).toContain(".print-actions, .commercial-document .print-actions, .app-shell { display: none !important; }");
    expect(css).toContain("body * { visibility: hidden !important; }");
    expect(css).toContain("@page thermal-receipt { size: 80mm auto; margin: 2mm; }");
    expect(css).toContain(".receipt-format-thermal .receipt-document");
  });
});
