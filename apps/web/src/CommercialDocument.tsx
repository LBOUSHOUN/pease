import type { ReactNode } from "react";
import { amountInFrenchWords } from "./amount-in-words";

export type CommercialDocumentLine = {
  id: string | number;
  reference?: string | null;
  designation: ReactNode;
  quantity: number;
  unitPriceCents?: number;
  amountCents: number;
  detail?: ReactNode;
  status?: string;
};

type TotalLine = { label: string; cents: number; emphasis?: boolean };

export type CommercialDocumentProps = {
  type: "FACTURE" | "BON D’ACHAT" | "AVOIR" | "BON DE LIVRAISON";
  number: string;
  date: string;
  company?: { name?: string | null; subtitle?: string | null; address?: string | null; phone?: string | null; email?: string | null; website?: string | null; ice?: string | null; taxId?: string | null; rc?: string | null };
  party?: { label: "Client" | "Fournisseur"; name?: string | null; phone?: string | null; address?: string | null; reference?: string | null };
  workerName?: string | null;
  lines: CommercialDocumentLine[];
  totals: TotalLine[];
  finalTotalCents: number;
  note?: string | null;
  footer?: string | null;
  showAmountInWords?: boolean;
  logoSrc?: string | null;
  thankYouText?: string | null;
  showCustomerSignature?: boolean;
  showStampSignature?: boolean;
};

export const formatMadCents = (cents: number) =>
  `${new Intl.NumberFormat("fr-FR", { minimumFractionDigits: 2, maximumFractionDigits: 2 }).format(cents / 100)} MAD`;

export function CommercialDocument(props: CommercialDocumentProps) {
  const density = props.lines.length >= 16 ? "large" : props.lines.length >= 9 ? "medium" : "small";
  const partyRows = [
    ["Nom", props.party?.name],
    ["Téléphone", props.party?.phone],
    ["Adresse", props.party?.address],
    ["Référence", props.party?.reference],
  ].filter((row): row is [string, string] => Boolean(row[1]));
  const companyContacts = [props.company?.address, props.company?.phone, props.company?.email, props.company?.website].filter(Boolean) as string[];
  const legalIds = [["ICE", props.company?.ice], ["IF", props.company?.taxId], ["RC", props.company?.rc]].filter((item) => item[1]);
  const isCustomerDocument = props.party?.label === "Client" && (props.type === "FACTURE" || props.type === "BON DE LIVRAISON");
  const hasReferences = props.lines.some((line) => Boolean(line.reference));
  const hasUnitPrices = props.lines.some((line) => line.unitPriceCents !== undefined);
  const hasStatuses = props.lines.some((line) => Boolean(line.status));
  const amountWordsLead = props.type === "FACTURE"
    ? "Arrêtée la présente facture à la somme de :"
    : "Arrêtée la présente pièce à la somme de :";

  return (
    <article className={`commercial-document density-${density}`} data-testid="commercial-document">
      <div className="commercial-brand-rule" aria-hidden="true" />
      <header className="commercial-header">
        <div className="commercial-company">
          <div className="commercial-brand-lockup">
            {props.logoSrc && <img className="commercial-logo" src={props.logoSrc} alt="" />}
            <div>
              <strong>{props.company?.name || "Double Library POS"}</strong>
              <small>{props.company?.subtitle || "Gestion commerciale"}</small>
            </div>
          </div>
          {props.company?.address && <span>{props.company.address}</span>}
          {props.company?.phone && <span>Tél. {props.company.phone}</span>}
          {props.company?.email && <span>{props.company.email}</span>}
          {props.company?.website && <span>{props.company.website}</span>}
          {legalIds.length > 0 && <span className="commercial-legal">{legalIds.map(([label, value]) => `${label} ${value}`).join(" · ")}</span>}
        </div>
        <div className="commercial-identity">
          <h1>{props.type}</h1>
          <strong>{props.number}</strong>
          <span>{new Date(props.date).toLocaleString("fr-MA")}</span>
        </div>
      </header>

      {(partyRows.length > 0 || props.workerName) && (
        <section className="commercial-meta">
          {props.party?.label && <h2>{props.party.label}</h2>}
          <dl>
            {partyRows.map(([label, value]) => <div key={label}><dt>{label}</dt><dd dir="auto">{value}</dd></div>)}
            {props.workerName && <div><dt>Établi par</dt><dd dir="auto">{props.workerName}</dd></div>}
          </dl>
        </section>
      )}

      <table className="commercial-table">
        <thead><tr>
          {hasReferences && <th className="commercial-reference">Référence</th>}
          <th>Désignation</th>
          <th className="commercial-number">Qté</th>
          {hasUnitPrices && <th className="commercial-number">P.U.</th>}
          <th className="commercial-number">Montant</th>
          {hasStatuses && <th>État</th>}
        </tr></thead>
        <tbody>{props.lines.map((line) => (
          <tr key={line.id}>
            {hasReferences && <td className="commercial-reference" dir="auto">{line.reference || "—"}</td>}
            <td dir="auto">{line.designation}{line.detail && <small>{line.detail}</small>}</td>
            <td className="commercial-number">{line.quantity}</td>
            {hasUnitPrices && <td className="commercial-number">{line.unitPriceCents === undefined ? "—" : formatMadCents(line.unitPriceCents)}</td>}
            <td className="commercial-number">{formatMadCents(line.amountCents)}</td>
            {hasStatuses && <td>{line.status || "—"}</td>}
          </tr>
        ))}</tbody>
      </table>

      <div className="commercial-settlement">
        <section className="commercial-summary">
          {props.note && <div className="commercial-note"><strong>Observations</strong><p>{props.note}</p></div>}
          <dl className="commercial-totals">
            {props.totals.map((total) => <div className={total.emphasis ? "grand-total" : ""} key={total.label}><dt>{total.label}</dt><dd>{formatMadCents(total.cents)}</dd></div>)}
          </dl>
        </section>
        {props.showAmountInWords !== false && <p className="commercial-words" dir="auto"><span>{amountWordsLead}</span><strong>{amountInFrenchWords(props.finalTotalCents)}</strong></p>}
      </div>
      {(props.showCustomerSignature || props.showStampSignature) && <section className="commercial-signatures" aria-label="Signatures">
        {props.showCustomerSignature && props.party?.label && <span>Signature {props.party.label.toLowerCase()}</span>}
        {props.showStampSignature && <span>Signature / Cachet</span>}
      </section>}
      <footer className="commercial-footer">
        {isCustomerDocument && props.thankYouText && <strong className="commercial-thanks">{props.thankYouText}</strong>}
        {props.footer && <span>{props.footer}</span>}
        {companyContacts.length > 0 && <span className="commercial-footer-contact">{companyContacts.join(" · ")}</span>}
      </footer>
    </article>
  );
}
