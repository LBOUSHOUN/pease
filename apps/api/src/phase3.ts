/* eslint-disable @typescript-eslint/no-explicit-any */
import type { FastifyInstance, FastifyReply } from "fastify";
import {
  customerCreateSchema,
  customerFiltersSchema,
  customerUpdateSchema,
  debtPaymentSchema,
  idParamSchema,
  registerCloseSchema,
  registerListFiltersSchema,
  registerMovementFiltersSchema,
  registerOpenSchema,
  saleCreateSchema,
  salesFiltersSchema,
} from "@maktaba/validation";
import { requirePermission } from "./auth.js";
import { sql } from "./db/index.js";
import { validatePriceAdjustment } from "./price-adjustment.js";

type Row = Record<string, any>;
const bad = (reply: FastifyReply, message: string, code = 400) =>
  reply.code(code).send({
    code:
      code === 409
        ? "CONFLICT"
        : code === 404
          ? "NOT_FOUND"
          : code === 403
            ? "FORBIDDEN"
            : "VALIDATION_ERROR",
    message,
  });
const pages = (total: number, page: number, pageSize: number) => ({
  page,
  pageSize,
  totalRows: total,
  totalPages: Math.max(1, Math.ceil(total / pageSize)),
});
const denominationTotal = (
  lines: { denominationCents: number; quantity: number }[],
) =>
  lines.reduce((sum, line) => sum + line.denominationCents * line.quantity, 0);
const summary = (row?: Row) => ({
  cashSalesCents: Number(row?.cash_sales_cents ?? 0),
  debtPaymentsCents: Number(row?.debt_payments_cents ?? 0),
  cashMovementCount: Number(row?.cash_movement_count ?? 0),
  saleCount: Number(row?.sale_count ?? 0),
  cashSaleCount: Number(row?.cash_sale_count ?? 0),
  employeeCount: Number(row?.employee_count ?? 0),
});
const expectedQuery = (tx: typeof sql, id: number) => tx<Row[]>`
  select r.opening_amount_cents,
    coalesce(sum(case when m.movement_type in ('cash_sale','customer_debt_payment','register_adjustment_in','expense_correction') then m.amount_cents when m.movement_type in ('register_adjustment_out','purchase_cash','supplier_payment','expense','customer_refund') then -m.amount_cents else 0 end),0)::bigint cash_delta,
    coalesce(sum(m.amount_cents) filter(where m.movement_type='cash_sale'),0)::bigint cash_sales_cents,
    coalesce(sum(m.amount_cents) filter(where m.movement_type='customer_debt_payment'),0)::bigint debt_payments_cents,
    count(m.id)::int cash_movement_count,
    (select count(*)::int from sales where cash_register_session_id=r.id) sale_count,
    (select count(*)::int from sales where cash_register_session_id=r.id and cash_paid_cents>0) cash_sale_count,
    (select count(distinct actor_id)::int from (
      select cashier_id actor_id from sales where cash_register_session_id=r.id
      union all select created_by from cash_movements where cash_register_session_id=r.id
    ) actors) employee_count
  from cash_register_sessions r left join cash_movements m on m.cash_register_session_id=r.id
  where r.id=${id} group by r.id`;

export async function registerPhase3(app: FastifyInstance) {
  app.get(
    "/api/register/status",
    { preHandler: requirePermission("register.view") },
    async () => {
      const rows = await sql<
        Row[]
      >`select r.*,u.full_name cashier_name from cash_register_sessions r join users u on u.id=r.cashier_id where r.status='open' limit 1`;
      if (!rows[0])
        return {
          isOpen: false,
          openingCashCents: 0,
          expectedCashCents: 0,
          currentCashCents: 0,
          summary: summary(),
        };
      const [totals] = await expectedQuery(sql, Number(rows[0].id));
      const opening = Number(rows[0].opening_amount_cents),
        expected = opening + Number(totals?.cash_delta ?? 0);
      return {
        isOpen: true,
        sessionId: Number(rows[0].id),
        cashierId: Number(rows[0].cashier_id),
        cashierName: rows[0].cashier_name,
        openedAt: rows[0].opened_at,
        openingCashCents: opening,
        expectedCashCents: expected,
        currentCashCents: expected,
        summary: summary(totals),
      };
    },
  );

  app.post(
    "/api/register/open",
    { preHandler: requirePermission("register.open") },
    async (req, reply) => {
      const parsed = registerOpenSchema.safeParse(req.body);
      if (!parsed.success) return bad(reply, "DonnÃ©es dâ€™ouverture invalides.");
      const x = parsed.data;
      if (
        x.denominations &&
        denominationTotal(x.denominations) !== x.openingCashCents
      )
        return bad(
          reply,
          "Le total des coupures doit correspondre au fonds de caisse.",
        );
      try {
        const result = await sql.begin(async (tx) => {
          const prior = await tx<
            Row[]
          >`select id,opening_amount_cents,opened_at from cash_register_sessions where cashier_id=${req.user!.id} and opening_idempotency_key=${x.idempotencyKey} limit 1`;
          if (prior[0])
            return {
              id: Number(prior[0].id),
              openingCashCents: Number(prior[0].opening_amount_cents),
              openedAt: prior[0].opened_at,
              duplicate: true,
            };
          await tx`select pg_advisory_xact_lock(31001)`;
          const open = await tx<
            Row[]
          >`select id from cash_register_sessions where status='open' for update`;
          if (open.length)
            throw Object.assign(new Error("OPEN_REGISTER"), {
              statusCode: 409,
            });
          const [created] = await tx<
            Row[]
          >`insert into cash_register_sessions(cashier_id,opening_amount_cents,opening_note,opening_idempotency_key) values(${req.user!.id},${x.openingCashCents},${x.note ?? null},${x.idempotencyKey}) returning id,opened_at`;
          for (const line of x.denominations ?? [])
            if (line.quantity)
              await tx`insert into cash_register_denominations(cash_register_session_id,denomination_cents,quantity,total_cents,phase) values(${created!.id},${line.denominationCents},${line.quantity},${line.denominationCents * line.quantity},'opening')`;
          await tx`insert into cash_movements(cash_register_session_id,movement_type,amount_cents,reason,created_by) values(${created!.id},'register_opening',${x.openingCashCents},${x.note ?? "Ouverture de caisse"},${req.user!.id})`;
          await tx`insert into audit_logs(user_id,action,entity_type,entity_id,new_values_json) values(${req.user!.id},'register.opened','cash_register',${created!.id},${JSON.stringify({ openingCashCents: x.openingCashCents })})`;
          return {
            id: Number(created!.id),
            openingCashCents: x.openingCashCents,
            openedAt: created!.opened_at,
            duplicate: false,
          };
        });
        return reply.code(result.duplicate ? 200 : 201).send(result);
      } catch (error) {
        if (
          (error as Error).message === "OPEN_REGISTER" ||
          (error as { code?: string }).code === "23505"
        )
          return bad(reply, "Vous avez dÃ©jÃ  une caisse ouverte.", 409);
        throw error;
      }
    },
  );

  app.post(
    "/api/register/close",
    { preHandler: requirePermission("register.close") },
    async (req, reply) => {
      const parsed = registerCloseSchema.safeParse(req.body);
      if (!parsed.success) return bad(reply, "DonnÃ©es de clÃ´ture invalides.");
      const x = parsed.data,
        actual = denominationTotal(x.denominations);
      if (actual !== x.actualCashCents)
        return bad(
          reply,
          "Le total des coupures ne correspond pas au montant rÃ©el.",
        );
      return sql.begin(async (tx) => {
        const duplicate = await tx<
          Row[]
        >`select id,expected_closing_cents,actual_closing_cents,difference_cents from cash_register_sessions where closing_idempotency_key=${x.idempotencyKey}`;
        if (duplicate[0])
          return {
            id: Number(duplicate[0].id),
            expectedCashCents: Number(duplicate[0].expected_closing_cents),
            actualCashCents: Number(duplicate[0].actual_closing_cents),
            differenceCents: Number(duplicate[0].difference_cents),
            duplicate: true,
          };
        const rows = await tx<
          Row[]
        >`select * from cash_register_sessions where status='open' for update`;
        if (!rows[0]) return bad(reply, "Aucune caisse ouverte.", 409);
        const [totals] = await expectedQuery(
          tx as unknown as typeof sql,
          Number(rows[0].id),
        );
        const expected =
            Number(rows[0].opening_amount_cents) +
            Number(totals?.cash_delta ?? 0),
          difference = actual - expected;
        if (difference !== 0 && !x.differenceReason?.trim())
          return bad(reply, "Un motif est obligatoire en cas dâ€™Ã©cart.");
        for (const line of x.denominations)
          if (line.quantity)
            await tx`insert into cash_register_denominations(cash_register_session_id,denomination_cents,quantity,total_cents,phase) values(${rows[0].id},${line.denominationCents},${line.quantity},${line.denominationCents * line.quantity},'closing')`;
        const [closed] = await tx<
          Row[]
        >`update cash_register_sessions set status='closed',closed_at=now(),closed_by=${req.user!.id},expected_closing_cents=${expected},actual_closing_cents=${actual},difference_cents=${difference},difference_reason=${x.differenceReason ?? null},closing_note=${x.note ?? null},closing_idempotency_key=${x.idempotencyKey},updated_at=now() where id=${rows[0].id} and status='open' returning id,closed_at`;
        if (!closed) return bad(reply, "La caisse vient dâ€™Ãªtre clÃ´turÃ©e.", 409);
        await tx`insert into cash_movements(cash_register_session_id,movement_type,amount_cents,reason,created_by) values(${closed.id},'register_closing',${actual},${x.note ?? "ClÃ´ture de caisse"},${req.user!.id})`;
        await tx`insert into audit_logs(user_id,action,entity_type,entity_id,new_values_json) values(${req.user!.id},'register.closed','cash_register',${closed.id},${JSON.stringify({ expected, actual, difference })})`;
        return {
          id: Number(closed.id),
          expectedCashCents: expected,
          actualCashCents: actual,
          differenceCents: difference,
          closedAt: closed.closed_at,
          duplicate: false,
        };
      });
    },
  );

  app.get(
    "/api/register/sessions",
    { preHandler: requirePermission("register.view") },
    async (req, reply) => {
      const p = registerListFiltersSchema.safeParse(req.query);
      if (!p.success) return bad(reply, "Filtres invalides.");
      const x = p.data,
        offset = (x.page - 1) * x.pageSize;
      const rows = await sql<
        Row[]
      >`select r.*,u.full_name cashier_name,count(*) over() total_count from cash_register_sessions r join users u on u.id=r.cashier_id where (${x.status}='all' or r.status=${x.status}) order by r.opened_at desc limit ${x.pageSize} offset ${offset}`;
      return {
        ...pages(Number(rows[0]?.total_count ?? 0), x.page, x.pageSize),
        rows: rows.map(registerRow),
      };
    },
  );
  app.get(
    "/api/register/sessions/:id",
    { preHandler: requirePermission("register.view") },
    async (req, reply) => {
      const p = idParamSchema.safeParse(req.params);
      if (!p.success) return bad(reply, "Identifiant invalide.");
      const rows = await sql<
        Row[]
      >`select r.*,u.full_name cashier_name from cash_register_sessions r join users u on u.id=r.cashier_id where r.id=${p.data.id}`;
      if (!rows[0]) return bad(reply, "Session de caisse introuvable.", 404);
      const den = await sql<
        Row[]
      >`select denomination_cents,quantity,total_cents,phase from cash_register_denominations where cash_register_session_id=${p.data.id} order by phase,denomination_cents desc`;
      const [totals] = await expectedQuery(sql, p.data.id);
      return {
        ...registerRow(rows[0]),
        denominations: den.map((d) => ({
          denominationCents: Number(d.denomination_cents),
          quantity: Number(d.quantity),
          totalCents: Number(d.total_cents),
          phase: d.phase,
        })),
        summary: summary(totals),
      };
    },
  );
  app.get(
    "/api/register/movements",
    { preHandler: requirePermission("register.movements.view") },
    async (req, reply) => {
      const p = registerMovementFiltersSchema.safeParse(req.query);
      if (!p.success) return bad(reply, "Filtres invalides.");
      const x = p.data,
        offset = (x.page - 1) * x.pageSize;
      const rows = await sql<
        Row[]
      >`select m.*,u.full_name worker_name,r.cashier_id,count(*) over() total_count from cash_movements m join users u on u.id=m.created_by join cash_register_sessions r on r.id=m.cash_register_session_id where (${x.sessionId ?? null}::int is null or m.cash_register_session_id=${x.sessionId ?? null}) and (${x.movementType ?? null}::text is null or m.movement_type=${x.movementType ?? null}) and (${x.startDate ?? null}::date is null or m.created_at>=${x.startDate ?? null}::date) and (${x.endDate ?? null}::date is null or m.created_at<(${x.endDate ?? null}::date+1)) order by m.created_at desc limit ${x.pageSize} offset ${offset}`;
      return {
        ...pages(Number(rows[0]?.total_count ?? 0), x.page, x.pageSize),
        rows: rows.map(movementRow),
      };
    },
  );

  app.get(
    "/api/customers",
    { preHandler: requirePermission("customers.view") },
    async (req, reply) => {
      const p = customerFiltersSchema.safeParse(req.query);
      if (!p.success) return bad(reply, "Filtres invalides.");
      const x = p.data,
        offset = (x.page - 1) * x.pageSize,
        pattern = `%${x.search}%`,
        order =
          x.sort === "currentDebtCents"
            ? sql`c.current_debt_cents`
            : x.sort === "createdAt"
              ? sql`c.created_at`
              : sql`lower(c.full_name)`,
        direction = x.direction === "desc" ? sql`desc` : sql`asc`;
      const rows = await sql<
        Row[]
      >`select c.*,count(*) over() total_count from customers c where (${x.search}='' or c.full_name ilike ${pattern} or coalesce(c.phone,'') ilike ${pattern} or coalesce(c.email,'') ilike ${pattern}) and (${x.status}='all' or c.is_active=${x.status === "active"}) and (${!x.debtOnly} or c.current_debt_cents>0) order by ${order} ${direction},c.id limit ${x.pageSize} offset ${offset}`;
      return {
        ...pages(Number(rows[0]?.total_count ?? 0), x.page, x.pageSize),
        rows: rows.map(customerRow),
      };
    },
  );
  app.post(
    "/api/customers",
    { preHandler: requirePermission("customers.manage") },
    async (req, reply) => {
      const p = customerCreateSchema.safeParse(req.body);
      if (!p.success) return bad(reply, "DonnÃ©es client invalides.");
      const x = p.data;
      const phone = normalizePhone(x.phone),
        email = x.email ?? null,
        address = x.address ?? null,
        notes = x.notes ?? null;
      const [row] = await sql<
        Row[]
      >`insert into customers(full_name,phone,email,address,notes,credit_limit_cents,created_by) values(${x.name},${phone},${email},${address},${notes},${x.creditLimitCents},${req.user!.id}) returning *`;
      await sql`insert into audit_logs(user_id,action,entity_type,entity_id) values(${req.user!.id},'customer.created','customer',${row!.id})`;
      return reply.code(201).send(customerRow(row!));
    },
  );
  app.get(
    "/api/customers/:id",
    { preHandler: requirePermission("customers.view") },
    async (req, reply) => {
      const p = idParamSchema.safeParse(req.params);
      if (!p.success) return bad(reply, "Identifiant invalide.");
      const [row] = await sql<
        Row[]
      >`select * from customers where id=${p.data.id}`;
      if (!row) return bad(reply, "Client introuvable.", 404);
      return customerRow(row);
    },
  );
  app.patch(
    "/api/customers/:id",
    { preHandler: requirePermission("customers.manage") },
    async (req, reply) => {
      const id = idParamSchema.safeParse(req.params),
        p = customerUpdateSchema.safeParse(req.body);
      if (!id.success || !p.success)
        return bad(reply, "DonnÃ©es client invalides.");
      const x = p.data,
        [before] = await sql<
          Row[]
        >`select * from customers where id=${id.data.id}`;
      if (!before) return bad(reply, "Client introuvable.", 404);
      const [row] = await sql<
        Row[]
      >`update customers set full_name=${x.name ?? before.full_name},phone=${x.phone === undefined ? before.phone : normalizePhone(x.phone)},email=${x.email === undefined ? before.email : x.email},address=${x.address === undefined ? before.address : x.address},notes=${x.notes === undefined ? before.notes : x.notes},credit_limit_cents=${x.creditLimitCents ?? before.credit_limit_cents},updated_at=now() where id=${id.data.id} returning *`;
      await sql`insert into audit_logs(user_id,action,entity_type,entity_id,old_values_json,new_values_json) values(${req.user!.id},'customer.updated','customer',${id.data.id},${JSON.stringify(customerRow(before))},${JSON.stringify(customerRow(row!))})`;
      return customerRow(row!);
    },
  );
  for (const action of ["activate", "deactivate"] as const)
    app.post(
      `/api/customers/:id/${action}`,
      { preHandler: requirePermission("customers.manage") },
      async (req, reply) => {
        const p = idParamSchema.safeParse(req.params);
        if (!p.success) return bad(reply, "Identifiant invalide.");
        const [row] = await sql<
          Row[]
        >`update customers set is_active=${action === "activate"},updated_at=now() where id=${p.data.id} returning *`;
        if (!row) return bad(reply, "Client introuvable.", 404);
        await sql`insert into audit_logs(user_id,action,entity_type,entity_id) values(${req.user!.id},${`customer.${action}d`},'customer',${p.data.id})`;
        return customerRow(row);
      },
    );
  app.get(
    "/api/customers/:id/credit-transactions",
    { preHandler: requirePermission("credit.view") },
    async (req, reply) => {
      const id = idParamSchema.safeParse(req.params),
        q = registerListFiltersSchema
          .pick({ page: true, pageSize: true })
          .safeParse(req.query);
      if (!id.success || !q.success) return bad(reply, "Filtres invalides.");
      const x = q.data,
        offset = (x.page - 1) * x.pageSize,
        rows = await sql<
          Row[]
        >`select t.*,u.full_name worker_name,count(*) over() total_count from customer_credit_transactions t join users u on u.id=t.created_by where t.customer_id=${id.data.id} order by t.created_at desc limit ${x.pageSize} offset ${offset}`;
      return {
        ...pages(Number(rows[0]?.total_count ?? 0), x.page, x.pageSize),
        rows: rows.map(creditRow),
      };
    },
  );
  app.post(
    "/api/customers/:id/payments",
    { preHandler: requirePermission("credit.manage") },
    async (req, reply) => {
      const id = idParamSchema.safeParse(req.params),
        p = debtPaymentSchema.safeParse(req.body);
      if (!id.success || !p.success) return bad(reply, "Paiement invalide.");
      const x = p.data;
      try {
        const result = await sql.begin(async (tx) => {
          const prior = await tx<
            Row[]
          >`select id,balance_after_cents from customer_credit_transactions where created_by=${req.user!.id} and idempotency_key=${x.idempotencyKey}`;
          if (prior[0])
            return {
              transactionId: Number(prior[0].id),
              remainingDebtCents: Number(prior[0].balance_after_cents),
              duplicate: true,
            };
          const [reg] = await tx<
            Row[]
          >`select id from cash_register_sessions where status='open' for update`;
          if (!reg) throw new Error("NO_REGISTER");
          const [customer] = await tx<
            Row[]
          >`select * from customers where id=${id.data.id} and is_active=true for update`;
          if (!customer) throw new Error("NO_CUSTOMER");
          const before = Number(customer.current_debt_cents);
          if (x.amountCents > before) throw new Error("EXCESS");
          const after = before - x.amountCents;
          await tx`update customers set current_debt_cents=${after},updated_at=now() where id=${id.data.id}`;
          const [ledger] = await tx<
            Row[]
          >`insert into customer_credit_transactions(customer_id,transaction_type,amount_cents,balance_before_cents,balance_after_cents,notes,cash_register_session_id,idempotency_key,created_by) values(${id.data.id},'debt_payment',${-x.amountCents},${before},${after},${x.note ?? null},${reg.id},${x.idempotencyKey},${req.user!.id}) returning id`;
          await tx`insert into cash_movements(cash_register_session_id,movement_type,amount_cents,reference_type,reference_id,reason,created_by) values(${reg.id},'customer_debt_payment',${x.amountCents},'customer_credit_transaction',${ledger!.id},${x.note ?? "RÃ¨glement dette client"},${req.user!.id})`;
          await tx`insert into audit_logs(user_id,action,entity_type,entity_id,new_values_json) values(${req.user!.id},'customer.debt_paid','customer',${id.data.id},${JSON.stringify({ amountCents: x.amountCents, before, after })})`;
          return {
            transactionId: Number(ledger!.id),
            remainingDebtCents: after,
            duplicate: false,
          };
        });
        return result;
      } catch (e) {
        const m = (e as Error).message;
        if (m === "NO_REGISTER")
          return bad(reply, "Ouvrez une caisse avant dâ€™encaisser.", 409);
        if (m === "NO_CUSTOMER")
          return bad(reply, "Client actif introuvable.", 404);
        if (m === "EXCESS")
          return bad(reply, "Le paiement dÃ©passe la dette actuelle.", 409);
        if ((e as { code?: string }).code === "23505")
          return bad(reply, "Paiement dÃ©jÃ  traitÃ©.", 409);
        throw e;
      }
    },
  );

  app.post(
    "/api/sales",
    { preHandler: requirePermission("sales.create") },
    async (req, reply) => {
      const p = saleCreateSchema.safeParse(req.body);
      if (!p.success) return bad(reply, "Vente invalide.");
      const headerKey = req.headers["idempotency-key"];
      if (
        headerKey !== undefined &&
        (typeof headerKey !== "string" || headerKey !== p.data.idempotencyKey)
      )
        return bad(reply, "La clÃ© dâ€™idempotence ne correspond pas Ã  la vente.");
      const x = p.data,
        merged = new Map<number, number>(),
        unitBarcodes = new Map<number, string[]>(),
        serializedUnitIds = new Map<number, number[]>(),
        requestedPricing = new Map<number, (typeof x.items)[number]>();
      for (const line of x.items) {
        const priorPricing = requestedPricing.get(line.productId);
        if (
          priorPricing &&
          JSON.stringify({
            finalUnitPriceCents: priorPricing.finalUnitPriceCents,
            priceAdjustmentType: priorPricing.priceAdjustmentType,
            priceAdjustmentValue: priorPricing.priceAdjustmentValue,
            priceAdjustmentReason: priorPricing.priceAdjustmentReason,
          }) !==
            JSON.stringify({
              finalUnitPriceCents: line.finalUnitPriceCents,
              priceAdjustmentType: line.priceAdjustmentType,
              priceAdjustmentValue: line.priceAdjustmentValue,
              priceAdjustmentReason: line.priceAdjustmentReason,
            })
        )
          return bad(
            reply,
            "Un mÃªme produit ne peut pas avoir deux prix diffÃ©rents dans la mÃªme vente.",
          );
        requestedPricing.set(line.productId, line);
        merged.set(
          line.productId,
          (merged.get(line.productId) ?? 0) + line.quantity,
        );
        if (line.unitBarcodes?.length)
          unitBarcodes.set(line.productId, [
            ...(unitBarcodes.get(line.productId) ?? []),
            ...line.unitBarcodes.map((barcode) => barcode.trim().toLowerCase()),
          ]);
        if (line.serializedUnits?.length)
          serializedUnitIds.set(line.productId, [
            ...(serializedUnitIds.get(line.productId) ?? []),
            ...line.serializedUnits.map((unit) => unit.id),
          ]);
      }
      try {
        const result = await sql.begin(async (tx) => {
          await tx`select pg_advisory_xact_lock(${req.user!.id},31002)`;
          const prior = await tx<
            Row[]
          >`select * from sales where cashier_id=${req.user!.id} and idempotency_key=${x.idempotencyKey}`;
          if (prior[0]) return saleResult(prior[0], true);
          const ids = [...merged.keys()].sort((a, b) => a - b),
            products = await tx<
              Row[]
            >`select * from products where id in ${sql(ids)} order by id for update`;
          if (products.length !== ids.length) throw new Error("PRODUCT");
          let total = 0,
            baseSubtotal = 0,
            totalDiscount = 0,
            totalMarkup = 0;
          const pricing = new Map<
            number,
            ReturnType<typeof validatePriceAdjustment>
          >();
          for (const product of products) {
            if (!product.is_active) throw new Error("INACTIVE");
            const productId = Number(product.id),
              qty = merged.get(productId)!,
              requested = requestedPricing.get(productId)!;
            const price = validatePriceAdjustment(
              Number(product.selling_price_cents),
              Number(product.purchase_price_cents),
              requested,
              req.user!.permissions,
            );
            pricing.set(productId, price);
            if (product.inventory_mode === "serialized") {
              const codes = unitBarcodes.get(Number(product.id)) ?? [];
              if (codes.length !== qty || new Set(codes).size !== codes.length)
                throw new Error("SERIALIZED_UNITS_REQUIRED");
              const units = await tx<Row[]>`select id,barcode,status from product_units
                where product_id=${product.id} and lower(trim(barcode)) in ${sql(codes)} for update`;
              if (units.length !== codes.length || units.some((unit) => unit.status !== "available"))
                throw new Error("SERIALIZED_UNIT_UNAVAILABLE");
              const requestedIds = serializedUnitIds.get(Number(product.id));
              if (requestedIds && (requestedIds.length !== units.length || units.some((unit) => !requestedIds.includes(Number(unit.id)))))
                throw new Error("SERIALIZED_UNIT_MISMATCH");
            } else if ((unitBarcodes.get(Number(product.id))?.length ?? 0) > 0) {
              throw new Error("SERIALIZED_UNITS_UNEXPECTED");
            }
            if (
              product.product_type === "physical_product" &&
              product.track_stock &&
              Number(product.current_stock) < qty
            )
              throw new Error("STOCK");
            total += qty * price.finalUnitPriceCents;
            baseSubtotal += qty * price.baseUnitPriceCents;
            totalDiscount += qty * price.discountPerUnitCents;
            totalMarkup += qty * price.markupPerUnitCents;
          }
          let cash = 0,
            credit = 0;
          if (x.paymentMode === "cash") {
            cash = total;
            if (x.cashPaidCents !== 0 && x.cashPaidCents !== total)
              throw new Error("ALLOCATION");
          } else if (x.paymentMode === "credit") {
            credit = total;
            if (x.cashPaidCents !== 0) throw new Error("ALLOCATION");
          } else {
            cash = x.cashPaidCents;
            if (cash <= 0 || cash >= total) throw new Error("ALLOCATION");
            credit = total - cash;
          }
          if (credit > 0 && !x.customerId) throw new Error("CUSTOMER_REQUIRED");
          let reg: Row | undefined;
          if (cash > 0) {
            [reg] = await tx<
              Row[]
            >`select * from cash_register_sessions where status='open' for update`;
            if (!reg) throw new Error("NO_REGISTER");
          }
          let customer: Row | undefined,
            beforeDebt = 0;
          if (credit > 0) {
            const customerId = x.customerId ?? null;
            [customer] = await tx<
              Row[]
            >`select * from customers where id=${customerId} and is_active=true for update`;
            if (!customer) throw new Error("CUSTOMER");
            beforeDebt = Number(customer.current_debt_cents);
            if (
              Number(customer.credit_limit_cents) > 0 &&
              beforeDebt + credit > Number(customer.credit_limit_cents)
            )
              throw new Error("LIMIT");
          }
          const [setting] = await tx<
            Row[]
          >`select next_sale_sequence from app_settings where id=1 for update`;
          const sequence = Number(setting?.next_sale_sequence ?? 1),
            number = `SALE-${new Date().getUTCFullYear()}-${String(sequence).padStart(6, "0")}`;
          await tx`update app_settings set next_sale_sequence=next_sale_sequence+1,updated_at=now() where id=1`;
          const [sale] = await tx<
            Row[]
          >`insert into sales(sale_number,customer_id,cashier_id,cash_register_session_id,subtotal_cents,discount_cents,total_cents,cash_paid_cents,credit_amount_cents,change_cents,payment_type,status,notes,idempotency_key) values(${number},${x.customerId ?? null},${req.user!.id},${reg?.id ?? null},${baseSubtotal},${totalDiscount},${total},${cash},${credit},0,${x.paymentMode},'completed',${x.note ?? null},${x.idempotencyKey}) returning *`;
          for (const product of products) {
            const productId = Number(product.id),
              qty = merged.get(productId)!,
              price = pricing.get(productId)!,
              line = qty * price.finalUnitPriceCents,
              lineDiscount = qty * price.discountPerUnitCents,
              adjustedAt = price.type ? new Date().toISOString() : null;
            const [saleItem] = await tx<Row[]>`insert into sale_items(sale_id,product_id,product_name_snapshot,sku_snapshot,barcode_snapshot,product_type_snapshot,quantity,unit_price_cents,base_unit_price_cents,purchase_price_snapshot_cents,discount_cents,line_total_cents,price_adjustment_type,price_adjustment_value,price_adjustment_reason,price_adjusted_by,price_adjusted_at) values(${sale!.id},${product.id},${product.name},${product.sku},${product.internal_barcode},${product.product_type},${qty},${price.finalUnitPriceCents},${price.baseUnitPriceCents},${product.purchase_price_cents},${lineDiscount},${line},${price.type},${price.value},${price.reason},${price.type ? req.user!.id : null},${adjustedAt}) returning id`;
            if (price.type)
              await tx`insert into audit_logs(user_id,action,entity_type,entity_id,new_values_json) values(${req.user!.id},'sale.price_adjusted','sale_item',${saleItem!.id},${JSON.stringify({ saleId: Number(sale!.id), saleNumber: number, productId, productName: product.name, quantity: qty, baseUnitPriceCents: price.baseUnitPriceCents, finalUnitPriceCents: price.finalUnitPriceCents, adjustmentType: price.type, adjustmentValue: price.value, reason: price.reason })})`;
            if (
              product.product_type === "physical_product" &&
              product.track_stock
            ) {
              const before = Number(product.current_stock);
              let after = before - qty;
              if (product.inventory_mode === "serialized") {
                const codes = unitBarcodes.get(Number(product.id))!;
                const changed = await tx<Row[]>`update product_units set status='sold',sale_id=${sale!.id},sale_item_id=${saleItem!.id},sold_at=now(),updated_at=now()
                  where product_id=${product.id} and status='available' and lower(trim(barcode)) in ${sql(codes)} returning id`;
                if (changed.length !== qty) throw new Error("SERIALIZED_UNIT_UNAVAILABLE");
                const [reconciled] = await tx<Row[]>`select current_stock from products where id=${product.id}`;
                after = Number(reconciled!.current_stock);
              } else {
                await tx`update products set current_stock=${after},updated_at=now() where id=${product.id}`;
              }
              await tx`insert into stock_movements(product_id,movement_type,quantity_change,stock_before,stock_after,reference_type,reference_id,reason,created_by) values(${product.id},'sale',${-qty},${before},${after},'sale',${sale!.id},'Vente',${req.user!.id})`;
            }
          }
          if (cash > 0)
            await tx`insert into cash_movements(cash_register_session_id,movement_type,amount_cents,reference_type,reference_id,reason,created_by) values(${reg!.id},'cash_sale',${cash},'sale',${sale!.id},${`Vente ${number}`},${req.user!.id})`;
          if (credit > 0) {
            const after = beforeDebt + credit;
            await tx`update customers set current_debt_cents=${after},updated_at=now() where id=${customer!.id}`;
            await tx`insert into customer_credit_transactions(customer_id,sale_id,transaction_type,amount_cents,balance_before_cents,balance_after_cents,notes,created_by) values(${customer!.id},${sale!.id},'credit_sale',${credit},${beforeDebt},${after},${x.note ?? `Vente ${number}`},${req.user!.id})`;
          }
          await tx`insert into audit_logs(user_id,action,entity_type,entity_id,new_values_json) values(${req.user!.id},'sale.created','sale',${sale!.id},${JSON.stringify({ number, baseSubtotal, totalDiscount, totalMarkup, total, cash, credit })})`;
          return saleResult(sale!, false);
        });
        return reply.code(result.duplicate ? 200 : 201).send(result);
      } catch (e) {
        const m = (e as Error).message;
        if (m === "PRICE_PERMISSION")
          return bad(
            reply,
            "Vous nâ€™avez pas lâ€™autorisation de modifier le prix de vente.",
            403,
          );
        if (m === "BELOW_COST")
          return bad(
            reply,
            "La vente sous le prix dâ€™achat nÃ©cessite une autorisation supplÃ©mentaire.",
            403,
          );
        if (["PRICE_DATA", "PRICE_CALCULATION", "PRICE_UNCHANGED", "ADJUSTMENT_VALUE"].includes(m))
          return bad(reply, "La modification du prix est invalide.");
        if (m === "STOCK") return bad(reply, "Stock insuffisant.", 409);
        if (m === "SERIALIZED_UNITS_REQUIRED")
          return bad(reply, "Scannez chaque unitÃ© sÃ©rialisÃ©e avant la vente.", 409);
        if (m === "SERIALIZED_UNIT_UNAVAILABLE")
          return bad(reply, "Cette unitÃ© a dÃ©jÃ  Ã©tÃ© vendue ou nâ€™est plus disponible.", 409);
        if (m === "SERIALIZED_UNIT_MISMATCH")
          return bad(reply, "La rÃ©fÃ©rence de lâ€™unitÃ© ne correspond pas Ã  son code-barres.", 409);
        if (m === "SERIALIZED_UNITS_UNEXPECTED")
          return bad(reply, "Les codes dâ€™unitÃ© ne sont pas autorisÃ©s pour ce produit.", 400);
        if (m === "INACTIVE")
          return bad(reply, "Un produit est dÃ©sactivÃ©.", 409);
        if (m === "PRODUCT") return bad(reply, "Produit introuvable.", 404);
        if (m === "NO_REGISTER")
          return bad(reply, "Ouvrez une caisse pour la part comptant.", 409);
        if (m === "CUSTOMER_REQUIRED" || m === "CUSTOMER")
          return bad(
            reply,
            "Un client actif est obligatoire pour le crÃ©dit.",
            409,
          );
        if (m === "LIMIT")
          return bad(
            reply,
            "La limite de crÃ©dit du client serait dÃ©passÃ©e.",
            409,
          );
        if (m === "ALLOCATION")
          return bad(reply, "La rÃ©partition du paiement est invalide.");
        if ((e as { code?: string }).code === "23505")
          return bad(reply, "Cette vente a dÃ©jÃ  Ã©tÃ© traitÃ©e.", 409);
        throw e;
      }
    },
  );
  app.get(
    "/api/sales",
    { preHandler: requirePermission("sales.view") },
    async (req, reply) => {
      const p = salesFiltersSchema.safeParse(req.query);
      if (!p.success) return bad(reply, "Filtres invalides.");
      const x = p.data,
        offset = (x.page - 1) * x.pageSize,
        pattern = `%${x.search}%`,
        order =
          x.sort === "totalCents"
            ? sql`s.total_cents`
            : x.sort === "saleNumber"
              ? sql`s.sale_number`
              : sql`s.created_at`,
        direction = x.direction === "asc" ? sql`asc` : sql`desc`;
      const rows = await sql<
        Row[]
      >`select s.*,c.full_name customer_name,u.full_name worker_name,count(si.id)::int item_count,count(*) over() total_count from sales s left join customers c on c.id=s.customer_id join users u on u.id=s.cashier_id join sale_items si on si.sale_id=s.id where (${x.search}='' or s.sale_number ilike ${pattern} or coalesce(c.full_name,'') ilike ${pattern}) and (${x.customerId ?? null}::int is null or s.customer_id=${x.customerId ?? null}) and (${x.workerId ?? null}::int is null or s.cashier_id=${x.workerId ?? null}) and (${x.paymentMode ?? null}::text is null or s.payment_type=${x.paymentMode ?? null}) and (${x.startDate ?? null}::date is null or s.created_at>=${x.startDate ?? null}::date) and (${x.endDate ?? null}::date is null or s.created_at<(${x.endDate ?? null}::date+1)) and (${x.minAmountCents ?? null}::bigint is null or s.total_cents>=${x.minAmountCents ?? null}) and (${x.maxAmountCents ?? null}::bigint is null or s.total_cents<=${x.maxAmountCents ?? null}) group by s.id,c.full_name,u.full_name order by ${order} ${direction},s.id desc limit ${x.pageSize} offset ${offset}`;
      return {
        ...pages(Number(rows[0]?.total_count ?? 0), x.page, x.pageSize),
        rows: rows.map(saleRow),
      };
    },
  );
  app.get(
    "/api/sales/:id",
    { preHandler: requirePermission("sales.view") },
    async (req, reply) => {
      const p = idParamSchema.safeParse(req.params);
      if (!p.success) return bad(reply, "Identifiant invalide.");
      const [row] = await sql<
        Row[]
      >`select s.*,c.full_name customer_name,u.full_name worker_name,(select count(*) from sale_items where sale_id=s.id)::int item_count,a.shop_name,a.phone shop_phone,a.address shop_address,a.receipt_footer,a.business_subtitle,a.email shop_email,a.website,a.ice,a.tax_id,a.rc,a.print_logo_data_url,a.a4_show_logo,a.a4_show_address,a.a4_show_phone,a.a4_show_email,a.a4_show_legal_ids,a.a4_show_thank_you,a.a4_thank_you_text,a.a4_footer_text,a.a4_signature_client,a.a4_signature_stamp,a.thermal_show_logo,a.thermal_show_shop_name,a.thermal_show_address,a.thermal_show_phone,a.thermal_show_ice,a.thermal_show_sale_number,a.thermal_show_cashier,a.thermal_show_customer,a.thermal_footer_text from sales s left join customers c on c.id=s.customer_id join users u on u.id=s.cashier_id cross join app_settings a where s.id=${p.data.id}`;
      if (!row) return bad(reply, "Vente introuvable.", 404);
      const items = await sql<
          Row[]
        >`select * from sale_items where sale_id=${p.data.id} order by id`,
        moves = req.user!.permissions.includes("stock.view")
          ? await sql<
              Row[]
            >`select m.*,p.name product_name,u.full_name worker_name from stock_movements m join products p on p.id=m.product_id join users u on u.id=m.created_by where m.reference_type='sale' and m.reference_id=${p.data.id}`
          : [],
        [credit] = await sql<
          Row[]
        >`select t.*,u.full_name worker_name from customer_credit_transactions t join users u on u.id=t.created_by where t.sale_id=${p.data.id}`;
      return {
        ...saleRow(row),
        subtotalCents: Number(row.subtotal_cents),
        discountCents: Number(row.discount_cents),
        markupCents: Math.max(
          0,
          Number(row.total_cents) -
            (Number(row.subtotal_cents) - Number(row.discount_cents)),
        ),
        changeCents: Number(row.change_cents),
        registerSessionId: row.cash_register_session_id
          ? Number(row.cash_register_session_id)
          : null,
        notes: row.notes,
        shopName: row.shop_name,
        shopPhone: row.shop_phone,
        shopAddress: row.shop_address,
        receiptFooter: row.receipt_footer,
        printSettings: {
          businessSubtitle: row.business_subtitle,
          email: row.shop_email,
          website: row.website,
          ice: row.ice,
          taxId: row.tax_id,
          rc: row.rc,
          printLogoDataUrl: row.print_logo_data_url,
          a4ShowLogo: row.a4_show_logo,
          a4ShowAddress: row.a4_show_address,
          a4ShowPhone: row.a4_show_phone,
          a4ShowEmail: row.a4_show_email,
          a4ShowLegalIds: row.a4_show_legal_ids,
          a4ShowThankYou: row.a4_show_thank_you,
          a4ThankYouText: row.a4_thank_you_text,
          a4FooterText: row.a4_footer_text,
          a4SignatureClient: row.a4_signature_client,
          a4SignatureStamp: row.a4_signature_stamp,
          thermalShowLogo: row.thermal_show_logo,
          thermalShowShopName: row.thermal_show_shop_name,
          thermalShowAddress: row.thermal_show_address,
          thermalShowPhone: row.thermal_show_phone,
          thermalShowIce: row.thermal_show_ice,
          thermalShowSaleNumber: row.thermal_show_sale_number,
          thermalShowCashier: row.thermal_show_cashier,
          thermalShowCustomer: row.thermal_show_customer,
          thermalFooterText: row.thermal_footer_text,
        },
        items: items.map((i) => ({
          id: Number(i.id),
          productId: Number(i.product_id),
          productName: i.product_name_snapshot,
          productType: i.product_type_snapshot,
          sku: i.sku_snapshot,
          barcode: i.barcode_snapshot,
          quantity: Number(i.quantity),
          unitPriceCents: Number(i.unit_price_cents),
          baseUnitPriceCents: Number(i.base_unit_price_cents),
          lineTotalCents: Number(i.line_total_cents),
          priceAdjustmentType: i.price_adjustment_type,
          priceAdjustmentValue:
            i.price_adjustment_value === null
              ? null
              : Number(i.price_adjustment_value),
          priceAdjustmentReason: i.price_adjustment_reason,
          priceAdjustedBy:
            i.price_adjusted_by === null ? null : Number(i.price_adjusted_by),
          priceAdjustedAt: i.price_adjusted_at,
        })),
        stockMovements: moves.map((m) => ({
          id: Number(m.id),
          productId: Number(m.product_id),
          productName: m.product_name,
          movementType: m.movement_type,
          quantityChange: Number(m.quantity_change),
          stockBefore: Number(m.stock_before),
          stockAfter: Number(m.stock_after),
          workerId: Number(m.created_by),
          workerName: m.worker_name,
          reason: m.reason,
          referenceType: m.reference_type,
          referenceId: Number(m.reference_id),
          createdAt: m.created_at,
        })),
        creditTransaction: credit ? creditRow(credit) : null,
      };
    },
  );
}

const normalizePhone = (value: string | null | undefined) =>
  value?.replace(/[\s().-]/g, "") || null;
const customerRow = (r: Row) => ({
  id: Number(r.id),
  name: r.full_name,
  phone: r.phone,
  email: r.email,
  address: r.address,
  notes: r.notes,
  creditLimitCents: Number(r.credit_limit_cents),
  currentDebtCents: Number(r.current_debt_cents),
  isActive: Boolean(r.is_active),
  createdBy: r.created_by ? Number(r.created_by) : null,
  createdAt: r.created_at,
  updatedAt: r.updated_at,
});
const registerRow = (r: Row) => ({
  id: Number(r.id),
  cashierId: Number(r.cashier_id),
  cashierName: r.cashier_name,
  openedAt: r.opened_at,
  openingCashCents: Number(r.opening_amount_cents),
  closedAt: r.closed_at,
  expectedCashCents:
    r.expected_closing_cents === null ? null : Number(r.expected_closing_cents),
  actualCashCents:
    r.actual_closing_cents === null ? null : Number(r.actual_closing_cents),
  differenceCents:
    r.difference_cents === null ? null : Number(r.difference_cents),
  differenceReason: r.difference_reason,
  openingNote: r.opening_note,
  closingNote: r.closing_note,
  status: r.status,
});
const movementRow = (r: Row) => ({
  id: Number(r.id),
  registerSessionId: Number(r.cash_register_session_id),
  movementType: r.movement_type,
  amountCents: Number(r.amount_cents),
  direction: ["register_adjustment_out"].includes(String(r.movement_type))
    ? "out"
    : "in",
  reason: r.reason,
  referenceType: r.reference_type,
  referenceId: r.reference_id ? Number(r.reference_id) : null,
  workerId: Number(r.created_by),
  workerName: r.worker_name,
  createdAt: r.created_at,
});
const creditRow = (r: Row) => ({
  id: Number(r.id),
  customerId: Number(r.customer_id),
  saleId: r.sale_id ? Number(r.sale_id) : null,
  registerSessionId: r.cash_register_session_id
    ? Number(r.cash_register_session_id)
    : null,
  transactionType: r.transaction_type,
  amountCents: Number(r.amount_cents),
  balanceBeforeCents: Number(
    r.balance_before_cents ??
      Number(r.balance_after_cents) - Number(r.amount_cents),
  ),
  balanceAfterCents: Number(r.balance_after_cents),
  notes: r.notes,
  workerId: Number(r.created_by),
  workerName: r.worker_name,
  createdAt: r.created_at,
});
const saleResult = (r: Row, duplicate: boolean) => ({
  id: Number(r.id),
  saleNumber: r.sale_number,
  subtotalCents: Number(r.subtotal_cents),
  totalCents: Number(r.total_cents),
  cashPaidCents: Number(r.cash_paid_cents),
  creditAmountCents: Number(r.credit_amount_cents),
  paymentMode: r.payment_type,
  duplicate,
});
const saleRow = (r: Row) => ({
  id: Number(r.id),
  saleNumber: r.sale_number,
  createdAt: r.created_at,
  customerId: r.customer_id ? Number(r.customer_id) : null,
  customerName: r.customer_name ?? null,
  workerId: Number(r.cashier_id),
  workerName: r.worker_name,
  itemCount: Number(r.item_count),
  totalCents: Number(r.total_cents),
  cashPaidCents: Number(r.cash_paid_cents),
  creditAmountCents: Number(r.credit_amount_cents),
  paymentMode: r.payment_type,
  status: r.status,
});
