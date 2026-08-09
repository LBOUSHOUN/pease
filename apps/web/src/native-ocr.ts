import { invoke } from "@tauri-apps/api/core";
import { isNativeDesktop } from "./desktop-session";

export type OcrStatus = {
  available: boolean;
  languages: string[];
  engineVersion: string | null;
  errorCode: string | null;
};

export type OcrDiagnostic = {
  available: boolean;
  packaged: boolean;
  executableAvailable: boolean;
  dllsAvailable: boolean;
  tessdataAvailable: boolean;
  languages: string[];
  versionDetected: boolean;
  listLangsStarted: boolean;
  listLangsExitSuccess: boolean;
  listLangsExitCode: number | null;
  listLangsStdoutPresent: boolean;
  listLangsStderrPresent: boolean;
  parsedLanguageCount: number;
  requiredAraDetected: boolean;
  requiredEngDetected: boolean;
  requiredFraDetected: boolean;
  tessdataArgumentApplied: boolean;
  childDllEnvironmentApplied: boolean;
  languageFilesInSelectedTessdata: number;
  araFileInSelectedTessdata: boolean;
  engFileInSelectedTessdata: boolean;
  fraFileInSelectedTessdata: boolean;
  listLangsRawLineCount: number;
  listLangsNonEmptyLineCount: number;
  listLangsHeadingDetected: boolean;
  listLangsHeadingAdvertisedCount: number | null;
  listLangsCandidateCodeCount: number;
  stdoutUtf8LossyUsed: boolean;
  stdoutBomDetected: boolean;
  stdoutContainsNulBytes: boolean;
  selectedRuntimeConsistency: boolean;
  ocrRootHasWindowsVerbatimPrefix: boolean;
  tessdataHasWindowsVerbatimPrefix: boolean;
  executableHasWindowsVerbatimPrefix: boolean;
  tessdataIsAbsolute: boolean;
  tessdataIsUnc: boolean;
  tessdataArgumentNormalizationApplied: boolean;
  filesystemPathAndChildArgumentEquivalent: boolean;
  errorCode: string | null;
};

export type BookOcrResult = {
  title: string | null;
  author: string | null;
  isbn10: string | null;
  isbn13: string | null;
  titleConfidence: number | null;
  authorConfidence: number | null;
  alternatives: Array<{
    text: string;
    confidence: number | null;
    language?: string | null;
  }>;
  detectedLanguages: string[];
  warnings: string[];
  qualityDiagnostic?: {
    passesExecuted: number;
    preprocessingVariants: number;
    tsvWords: number;
    visualLines: number;
    titleCandidates: number;
    winningCandidateLineCount: number;
    winningOcrAverageConfidence: number | null;
    winningGeometryScore: number | null;
    winningAgreementScore: number | null;
    selectedPsm: string | null;
    dominantScript: string | null;
    selectedRegionContributed: boolean;
    lines: Array<{
      index: number;
      script: "arabic" | "latin" | "mixed" | "numeric" | "other";
      confidence: number;
      normalizedCharacterCount: number;
      relativeTop: number;
      relativeLeft: number;
      relativeRight: number;
      relativeHeight: number;
      source: "full-cover" | "selected-region";
      languagePass: string;
      supportingPassCount: number;
      layoutGroup: number;
      psm: string;
      titleLike: boolean;
      rejectionReason: string | null;
      developerPreview: string | null;
    }>;
    candidateAttempts: Array<{
      lineIndices: number[];
      lineCount: number;
      averageOcrConfidence: number | null;
      geometryScore: number | null;
      titleLikenessScore: number | null;
      agreementScore: number | null;
      selectedRegionBonus: boolean;
      penaltiesApplied: string[];
      finalScore: number | null;
      accepted: boolean;
      rejectionReason: string | null;
    }>;
    words: Array<{
      index: number;
      languagePass: string;
      psm: string;
      imageVariant: string;
      confidence: number;
      relativeLeft: number;
      relativeTop: number;
      relativeWidth: number;
      relativeHeight: number;
      script: "arabic" | "latin" | "mixed" | "numeric" | "other";
      lineAssignment: number;
      retained: boolean;
      rejectionReason: string | null;
      developerPreview: string | null;
    }>;
    processBudget: number;
    fallbackUsed: boolean;
    selectedRegionRequested: boolean;
    selectedRegionExecuted: boolean;
    selectedRegionWidth: number;
    selectedRegionHeight: number;
    selectedRegionUpscaledWidth: number;
    selectedRegionUpscaledHeight: number;
    selectedRegionWordCount: number;
    selectedRegionLineCount: number;
  };
};

const messages: Record<string, string> = {
  OCR_UNAVAILABLE: "Le module de lecture locale n’est pas disponible sur cet appareil.",
  OCR_RUNTIME_MISSING: "Le moteur OCR n’est pas disponible dans cette installation.",
  OCR_DLL_LOAD_FAILED: "Le moteur OCR n’a pas pu charger ses composants.",
  OCR_LANGUAGE_MISSING: "Les fichiers de langue OCR sont incomplets.",
  OCR_PROCESS_START_FAILED: "Le moteur OCR n’a pas pu démarrer.",
  OCR_PROCESS_EXIT_FAILED: "La lecture de l’image a échoué.",
  OCR_EMPTY_OUTPUT: "Aucun texte exploitable n’a été détecté.",
  OCR_TSV_INVALID: "La réponse du moteur OCR est invalide.",
  OCR_INVALID_IMAGE: "Cette image est illisible ou endommagée.",
  OCR_UNSUPPORTED_FORMAT: "Format non pris en charge. Utilisez JPG, PNG ou WEBP.",
  OCR_IMAGE_TOO_LARGE: "L’image est trop volumineuse. Choisissez une image plus petite.",
  OCR_TIMEOUT: "L’analyse a pris trop de temps. Recadrez la couverture puis réessayez.",
  OCR_NO_TEXT: "Aucun texte fiable n’a été détecté. Saisissez le nom manuellement.",
  OCR_LANGUAGE_UNAVAILABLE: "Les fichiers de langue nécessaires ne sont pas installés.",
  OCR_PROCESS_FAILED: "L’analyse locale a échoué. Réessayez avec une photo plus nette.",
  OCR_TEMP_CLEANUP_FAILED: "Le nettoyage temporaire a échoué. Redémarrez l’application.",
  OCR_SELECTED_REGION_NOT_EXECUTED: "La zone sélectionnée n’a pas pu être analysée.",
};

export class NativeOcrError extends Error {
  constructor(public readonly code: string) {
    super(messages[code] ?? messages.OCR_PROCESS_FAILED);
    this.name = "NativeOcrError";
  }
}

function failureCode(reason: unknown) {
  if (reason && typeof reason === "object" && "code" in reason) {
    const code = String((reason as { code: unknown }).code);
    if (code.startsWith("OCR_")) return code;
  }
  const raw = reason instanceof Error ? reason.message : String(reason ?? "");
  return Object.keys(messages).find((code) => raw.includes(code)) ?? "OCR_PROCESS_FAILED";
}

export async function getNativeOcrStatus(): Promise<OcrStatus> {
  if (!isNativeDesktop())
    return {
      available: false,
      languages: [],
      engineVersion: null,
      errorCode: "BROWSER_NOT_NATIVE",
    };
  try {
    return await invoke<OcrStatus>("get_ocr_status");
  } catch {
    return {
      available: false,
      languages: [],
      engineVersion: null,
      errorCode: "OCR_UNAVAILABLE",
    };
  }
}

export async function diagnoseNativeOcrRuntime(): Promise<OcrDiagnostic> {
  if (!isNativeDesktop()) {
    return {
      available: false,
      packaged: false,
      executableAvailable: false,
      dllsAvailable: false,
      tessdataAvailable: false,
      languages: [],
      versionDetected: false,
      listLangsStarted: false,
      listLangsExitSuccess: false,
      listLangsExitCode: null,
      listLangsStdoutPresent: false,
      listLangsStderrPresent: false,
      parsedLanguageCount: 0,
      requiredAraDetected: false,
      requiredEngDetected: false,
      requiredFraDetected: false,
      tessdataArgumentApplied: false,
      childDllEnvironmentApplied: false,
      languageFilesInSelectedTessdata: 0,
      araFileInSelectedTessdata: false,
      engFileInSelectedTessdata: false,
      fraFileInSelectedTessdata: false,
      listLangsRawLineCount: 0,
      listLangsNonEmptyLineCount: 0,
      listLangsHeadingDetected: false,
      listLangsHeadingAdvertisedCount: null,
      listLangsCandidateCodeCount: 0,
      stdoutUtf8LossyUsed: false,
      stdoutBomDetected: false,
      stdoutContainsNulBytes: false,
      selectedRuntimeConsistency: false,
      ocrRootHasWindowsVerbatimPrefix: false,
      tessdataHasWindowsVerbatimPrefix: false,
      executableHasWindowsVerbatimPrefix: false,
      tessdataIsAbsolute: false,
      tessdataIsUnc: false,
      tessdataArgumentNormalizationApplied: false,
      filesystemPathAndChildArgumentEquivalent: false,
      errorCode: "BROWSER_NOT_NATIVE",
    };
  }
  try {
    return await invoke<OcrDiagnostic>("diagnose_ocr_runtime");
  } catch {
    return {
      available: false,
      packaged: false,
      executableAvailable: false,
      dllsAvailable: false,
      tessdataAvailable: false,
      languages: [],
      versionDetected: false,
      listLangsStarted: false,
      listLangsExitSuccess: false,
      listLangsExitCode: null,
      listLangsStdoutPresent: false,
      listLangsStderrPresent: false,
      parsedLanguageCount: 0,
      requiredAraDetected: false,
      requiredEngDetected: false,
      requiredFraDetected: false,
      tessdataArgumentApplied: false,
      childDllEnvironmentApplied: false,
      languageFilesInSelectedTessdata: 0,
      araFileInSelectedTessdata: false,
      engFileInSelectedTessdata: false,
      fraFileInSelectedTessdata: false,
      listLangsRawLineCount: 0,
      listLangsNonEmptyLineCount: 0,
      listLangsHeadingDetected: false,
      listLangsHeadingAdvertisedCount: null,
      listLangsCandidateCodeCount: 0,
      stdoutUtf8LossyUsed: false,
      stdoutBomDetected: false,
      stdoutContainsNulBytes: false,
      selectedRuntimeConsistency: false,
      ocrRootHasWindowsVerbatimPrefix: false,
      tessdataHasWindowsVerbatimPrefix: false,
      executableHasWindowsVerbatimPrefix: false,
      tessdataIsAbsolute: false,
      tessdataIsUnc: false,
      tessdataArgumentNormalizationApplied: false,
      filesystemPathAndChildArgumentEquivalent: false,
      errorCode: "OCR_PROCESS_START_FAILED",
    };
  }
}

export async function analyzeBookCover(
  file: File,
  options: { titleRegion?: boolean } = {},
): Promise<BookOcrResult> {
  if (!isNativeDesktop()) throw new NativeOcrError("OCR_UNAVAILABLE");
  try {
    const bytes = Array.from(new Uint8Array(await file.arrayBuffer()));
    return await invoke<BookOcrResult>("extract_book_metadata_from_image", {
      imageBytes: bytes,
      mimeType: file.type,
      titleRegion: options.titleRegion ?? false,
    });
  } catch (reason) {
    throw new NativeOcrError(failureCode(reason));
  }
}
