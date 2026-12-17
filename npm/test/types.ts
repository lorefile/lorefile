// Compiled with `tsc -p npm/test` (strict, no output): the README's calls type-check against
// index.d.ts and the generated answers.d.ts. Never run.
import { Space, Decider, Proposal, LorefileError, VERSION, FEATURES } from '../index';
import type { Check, Verdict, Report, WhereIs, Plan, Queued, Accepted, Json, ErrorKind } from '../index';

declare const console: { log(...args: unknown[]): void }; // no @types/node needed

async function main(): Promise<void> {
  const space: Space = await Space.load('shop/');
  const card = { payment_method_id: 'PM-88213', customer_id: 'CUS-0107', status: 'active' };
  const c: Check = await space.check('refund_order', { order: 'ORD-1007', rma: 'RET-501', payment_method: card, customer: 'CUS-0103' }, { caller: 'support-agent' });
  const verdict: Verdict = c.verdict;
  const failed: string[] = c.results.filter((r) => !r.passed).map((r) => r.id);
  const who: string = c.requires_approval_from;
  const skipped: number = (c.skipped ?? []).length;
  const record: Json = c.inputs[0].record;
  const text: string = await space.summary({ task: 'refund an order', maxWords: 60 });
  const where: WhereIs = await space.whereIs('Order');
  const table: string | null = where.table;
  const report: Report = await space.validate();
  const ok: boolean = report.ok && report.errors().length === 0;
  const pair: string[] | undefined = report.warnings()[0]?.pair;
  const ops = [{ op: 'add_term', term: 'purchase', means: 'Order', description: 'What Support calls an order.' }];
  const plan: Plan = await space.plan(ops);
  const queued: Queued = await space.propose(ops, { reason: 'Support says purchase', agent: 'support-agent' });
  const waiting: Proposal[] = await space.proposals();
  const id: string = waiting[0].id;
  const done: Accepted = await space.accept(waiting[0], Decider.person('Sam').app('support desk'));
  const scored: Space = space.function('fraud_score', async (orderId) => (orderId === 'O-1' ? 95 : 10));
  const owner: Space = space.includePrivate();
  const stale: boolean = await space.isStale();
  const fresh: Space = await space.refresh();
  const described: Json = await space.tool('describe', { name: 'Order' });
  try {
    await space.check('no_such_action');
  } catch (e) {
    if (e instanceof LorefileError) {
      const kind: ErrorKind = e.kind;
      const code: string | null = e.code;
      console.log(kind, code, e.diagnostics.map((d) => d.code), e.message);
    }
  }
  // @ts-expect-error a Proposal comes from space.proposals()
  new Proposal();
  // @ts-expect-error answer fields keep MCP's names
  c.requiresApprovalFrom;
  // @ts-expect-error propose needs its reason
  await space.propose(ops, {});
  console.log(VERSION, FEATURES, pair, verdict, failed, who, skipped, record, text, table, ok, plan.ok, queued.id, id, done.written, scored.dir, owner.includesPrivate, stale, fresh.dir, described);
}

main();
