import type { AppRuntimeStatus } from "./app-runtime";
import type { OcrDiagnostic } from "./native-ocr";

const yesNo = (value: boolean | undefined) =>
  value === undefined ? "Indisponible" : value ? "oui" : "non";

export function NativeRuntimeDiagnostic({
  native,
  enabled = false,
  status,
  ocr,
}: {
  native: boolean;
  enabled?: boolean;
  status?: AppRuntimeStatus;
  ocr?: OcrDiagnostic;
}) {
  if (!native || !enabled) return null;
  return (
    <details className="native-runtime-diagnostic" open>
      <summary>Diagnostic temporaire de l’assistant livre</summary>
      <dl>
        <dt>Exécution native</dt><dd>{yesNo(status?.isNative)}</dd>
        <dt>Application installée</dt><dd>{yesNo(status?.isPackaged)}</dd>
        <dt>Version de l’application</dt><dd>{status?.appVersion ?? "Indisponible"}</dd>
        <dt>Profil de compilation</dt><dd>{status?.buildProfile ?? "Indisponible"}</dd>
        <dt>OCR disponible</dt><dd>{yesNo(status?.ocrAvailable)}</dd>
        <dt>Exécutable OCR</dt><dd>{yesNo(ocr?.executableAvailable)}</dd>
        <dt>DLL requises</dt><dd>{yesNo(ocr?.dllsAvailable)}</dd>
        <dt>Modèles de langue</dt><dd>{yesNo(ocr?.tessdataAvailable)}</dd>
        <dt>Langues détectées</dt><dd>{ocr?.languages.join(", ") || "Indisponible"}</dd>
        <dt>Version détectée</dt><dd>{yesNo(ocr?.versionDetected)}</dd>
        <dt>Détection lancée</dt><dd>{yesNo(ocr?.listLangsStarted)}</dd>
        <dt>Sortie réussie</dt><dd>{yesNo(ocr?.listLangsExitSuccess)}</dd>
        <dt>Code de sortie</dt><dd>{ocr?.listLangsExitCode ?? "Indisponible"}</dd>
        <dt>Sortie standard présente</dt><dd>{yesNo(ocr?.listLangsStdoutPresent)}</dd>
        <dt>Erreur standard présente</dt><dd>{yesNo(ocr?.listLangsStderrPresent)}</dd>
        <dt>Nombre de langues analysées</dt><dd>{ocr?.parsedLanguageCount ?? 0}</dd>
        <dt>Arabe détecté</dt><dd>{yesNo(ocr?.requiredAraDetected)}</dd>
        <dt>Anglais détecté</dt><dd>{yesNo(ocr?.requiredEngDetected)}</dd>
        <dt>Français détecté</dt><dd>{yesNo(ocr?.requiredFraDetected)}</dd>
        <dt>Argument tessdata appliqué</dt><dd>{yesNo(ocr?.tessdataArgumentApplied)}</dd>
        <dt>Environnement DLL appliqué</dt><dd>{yesNo(ocr?.childDllEnvironmentApplied)}</dd>
        <dt>Fichiers de langue sélectionnés</dt><dd>{ocr?.languageFilesInSelectedTessdata ?? 0}</dd>
        <dt>Fichier arabe sélectionné</dt><dd>{yesNo(ocr?.araFileInSelectedTessdata)}</dd>
        <dt>Fichier anglais sélectionné</dt><dd>{yesNo(ocr?.engFileInSelectedTessdata)}</dd>
        <dt>Fichier français sélectionné</dt><dd>{yesNo(ocr?.fraFileInSelectedTessdata)}</dd>
        <dt>Lignes brutes</dt><dd>{ocr?.listLangsRawLineCount ?? 0}</dd>
        <dt>Lignes non vides</dt><dd>{ocr?.listLangsNonEmptyLineCount ?? 0}</dd>
        <dt>En-tête Tesseract détecté</dt><dd>{yesNo(ocr?.listLangsHeadingDetected)}</dd>
        <dt>Nombre annoncé par Tesseract</dt><dd>{ocr?.listLangsHeadingAdvertisedCount ?? "Indisponible"}</dd>
        <dt>Codes candidats</dt><dd>{ocr?.listLangsCandidateCodeCount ?? 0}</dd>
        <dt>Décodage UTF-8 avec remplacement</dt><dd>{yesNo(ocr?.stdoutUtf8LossyUsed)}</dd>
        <dt>BOM détecté</dt><dd>{yesNo(ocr?.stdoutBomDetected)}</dd>
        <dt>Octets NUL détectés</dt><dd>{yesNo(ocr?.stdoutContainsNulBytes)}</dd>
        <dt>Runtime sélectionné cohérent</dt><dd>{yesNo(ocr?.selectedRuntimeConsistency)}</dd>
        <dt>Racine OCR au format Windows étendu</dt><dd>{yesNo(ocr?.ocrRootHasWindowsVerbatimPrefix)}</dd>
        <dt>Tessdata au format Windows étendu</dt><dd>{yesNo(ocr?.tessdataHasWindowsVerbatimPrefix)}</dd>
        <dt>Exécutable au format Windows étendu</dt><dd>{yesNo(ocr?.executableHasWindowsVerbatimPrefix)}</dd>
        <dt>Tessdata absolu</dt><dd>{yesNo(ocr?.tessdataIsAbsolute)}</dd>
        <dt>Tessdata UNC</dt><dd>{yesNo(ocr?.tessdataIsUnc)}</dd>
        <dt>Normalisation de l’argument tessdata</dt><dd>{yesNo(ocr?.tessdataArgumentNormalizationApplied)}</dd>
        <dt>Chemins fichier et processus équivalents</dt><dd>{yesNo(ocr?.filesystemPathAndChildArgumentEquivalent)}</dd>
        <dt>Code d’erreur</dt><dd>{ocr?.errorCode ?? "aucun"}</dd>
      </dl>
    </details>
  );
}
