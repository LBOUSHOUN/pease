// @vitest-environment jsdom
import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import "@testing-library/jest-dom/vitest";
import { NativeRuntimeDiagnostic } from "./NativeRuntimeDiagnostic";

describe("diagnostic temporaire du runtime natif", () => {
  afterEach(cleanup);

  it("ne rend absolument rien dans le navigateur ou la PWA", () => {
    const { container } = render(
      <NativeRuntimeDiagnostic
        native={false}
        status={{ isNative: true, isPackaged: true, ocrAvailable: true }}
      />,
    );
    expect(container).toBeEmptyDOMElement();
  });

  it("affiche uniquement les capacités sûres dans Tauri", () => {
    render(
      <NativeRuntimeDiagnostic
        native
        enabled
        status={{ isNative: true, isPackaged: true, ocrAvailable: true }}
        ocr={{
          available: true,
          packaged: true,
          executableAvailable: true,
          dllsAvailable: true,
          tessdataAvailable: true,
          languages: ["ara", "eng", "fra"],
          versionDetected: true,
          listLangsStarted: true,
          listLangsExitSuccess: true,
          listLangsExitCode: 0,
          listLangsStdoutPresent: true,
          listLangsStderrPresent: false,
          parsedLanguageCount: 3,
          requiredAraDetected: true,
          requiredEngDetected: true,
          requiredFraDetected: true,
          tessdataArgumentApplied: true,
          childDllEnvironmentApplied: true,
          languageFilesInSelectedTessdata: 3,
          araFileInSelectedTessdata: true,
          engFileInSelectedTessdata: true,
          fraFileInSelectedTessdata: true,
          listLangsRawLineCount: 4,
          listLangsNonEmptyLineCount: 4,
          listLangsHeadingDetected: true,
          listLangsHeadingAdvertisedCount: 3,
          listLangsCandidateCodeCount: 3,
          stdoutUtf8LossyUsed: false,
          stdoutBomDetected: false,
          stdoutContainsNulBytes: false,
          selectedRuntimeConsistency: true,
          ocrRootHasWindowsVerbatimPrefix: true,
          tessdataHasWindowsVerbatimPrefix: true,
          executableHasWindowsVerbatimPrefix: true,
          tessdataIsAbsolute: true,
          tessdataIsUnc: false,
          tessdataArgumentNormalizationApplied: true,
          filesystemPathAndChildArgumentEquivalent: true,
          errorCode: null,
        }}
      />,
    );
    expect(screen.getByText("Diagnostic temporaire de l’assistant livre")).toBeVisible();
    expect(screen.getByText("ara, eng, fra")).toBeVisible();
    expect(document.body.textContent).not.toMatch(/[A-Z]:\\|tesseract\.exe|tessdata[\\/]/i);
  });

  it("reste masque dans une application native normale sans mode diagnostic", () => {
    const { container } = render(
      <NativeRuntimeDiagnostic native status={{ isNative: true, isPackaged: true, ocrAvailable: true }} />,
    );
    expect(container).toBeEmptyDOMElement();
  });
});
