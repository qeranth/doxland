<?php

declare(strict_types=1);

namespace App\Pay;

use App\Core\Actor;
use App\Core\CoreFailure;
use App\Core\CoreResponse;
use App\Pay\Data\Chains;
use App\Pay\Data\PayAccount;
use App\Pay\Data\PayAdminNetwork;
use App\Pay\Data\PayAdminTransfer;
use App\Pay\Data\PayCatalog;
use App\Pay\Data\PayClaim;
use App\Pay\Data\PayCreditEntry;
use App\Pay\Data\PayEraseCheck;
use App\Pay\Data\PayHealth;
use App\Pay\Data\PayLedgerTxn;
use App\Pay\Data\PayOrder;
use App\Pay\Data\PayOrderSummary;
use App\Pay\Data\PayOverview;
use App\Pay\Data\PayPage;
use App\Pay\Data\PayPricePreview;
use App\Pay\Data\PayPriceSet;
use App\Pay\Data\PayRankRow;
use App\Pay\Data\PayReviewItem;
use App\Pay\Data\PayStarsPayment;
use App\Support\Internal\Reader;
use App\Support\Internal\ServiceAuditEntry;
use App\Support\Internal\ServiceClient;
use App\Support\Internal\ServiceRefusal;
use App\Support\ValkeyHealth;
use Illuminate\Contracts\Cache\Repository as Cache;
use Illuminate\Support\Facades\Log;
use InvalidArgumentException;
use Throwable;

final class PayClient
{
    public const CATALOG_KEY = 'pay:catalog';

    public const CATALOG_TTL = 30;

    public const MAX_JSON_INTEGER = 9_007_199_254_740_992;

    public const PAGE_SIZE = 50;

    public const ORDER_CODES = ['rank_not_eligible', 'method_unavailable', 'network_unavailable', 'asset_unavailable', 'price_unavailable',
        'amount_below_minimum', 'too_many_open_orders', 'too_many_orders', 'too_many_unpaid', 'account_frozen', 'credit_insufficient',
        'capacity', 'payments_paused', 'stars_disabled', 'idempotency_key_mismatch', 'validation_failed', 'invalid'];

    public const TRANSITION_CODES = ['invalid_transition', 'order_expired', 'network_unavailable', 'asset_unavailable', 'price_unavailable',
        'amount_below_minimum', 'capacity', 'payments_paused', 'stars_disabled', 'account_frozen', 'too_many_orders', 'validation_failed', 'invalid'];

    public const CLAIM_CODES = ['too_many', 'invalid_transition', 'validation_failed', 'invalid'];

    public const ADMIN_CODES = ['not_allowed', 'stale', 'price_unavailable', 'refund_order_not_latest', 'refund_not_allowed', 'duplicate',
        'stars_disabled', 'payments_paused', 'no_change', 'elite_not_above_rich', 'stars_too_high', 'stars_margin_low', 'stale_price_version',
        'too_far', 'invalid_transition', 'validation_failed', 'invalid', 'payment_pending', 'not_found'];

    public const REVIEW_STATES = ['open', 'waiting_customer', 'auto', 'resolved'];

    public const TRANSFER_STATES = ['seen', 'final', 'orphaned', 'reversed', 'dust'];

    private const REFUSABLE = [400, 403, 409, 422, 429, 503];

    public function __construct(
        private readonly ServiceClient $client,
        private readonly Cache $cache,
        private readonly ValkeyHealth $valkey,
    ) {
        if ($client->service !== 'pay') {
            throw new InvalidArgumentException('PayClient needs the pay service client.');
        }
    }

    public function catalog(Actor $actor): PayCatalog
    {
        if (! $actor->isUser()) {
            $cached = $this->cachedCatalog();
            if ($cached !== null) {
                return PayCatalog::from(Reader::pay($cached, 'catalog'));
            }
        }
        $response = $this->expect($this->client->get('/catalog', [], $actor), [200], []);
        $catalog = PayCatalog::from(Reader::pay($response->json, 'catalog'));
        if (($catalog->account === null) !== ! $actor->isUser()) {
            throw PayUnavailable::malformed('account');
        }
        if (! $actor->isUser()) {
            $this->storeCatalog($response->json);
        }

        return $catalog;
    }

    public function createOrder(Actor $actor, string $product, string $method, ?string $network, ?string $asset, bool $useCredit, string $idempotencyKey, string $locale): PayOrder
    {
        $response = $this->expect($this->client->post('/orders', [
            'product' => $product,
            'method' => $method,
            'network' => $network,
            'asset' => $asset,
            'use_credit' => $useCredit,
            'idempotency_key' => $idempotencyKey,
            'origin' => 'site',
            'locale' => $locale,
        ], $actor), [200, 201], self::ORDER_CODES);

        return $this->order($response);
    }

    public function findOrder(Actor $actor, string $ref): PayOrder
    {
        return $this->order($this->expect($this->client->get('/orders/'.self::ref($ref), [], $actor), [200], []));
    }

    public function cancelOrder(Actor $actor, string $ref): PayOrder
    {
        return $this->order($this->expect($this->client->post('/orders/'.self::ref($ref).'/cancel', [], $actor), [200], self::TRANSITION_CODES));
    }

    public function remainder(Actor $actor, string $ref, string $network, string $asset): PayOrder
    {
        return $this->order($this->expect(
            $this->client->post('/orders/'.self::ref($ref).'/remainder', ['network' => $network, 'asset' => $asset], $actor),
            [200],
            self::TRANSITION_CODES,
        ));
    }

    /** @return array{id: string, outcome: string|null} */
    public function claim(Actor $actor, string $ref, string $network, string $txid): array
    {
        $response = $this->expect(
            $this->client->post('/orders/'.self::ref($ref).'/claim', ['network' => $network, 'txid' => $txid], $actor),
            [202],
            self::CLAIM_CODES,
        );
        $claim = Reader::pay($response->json, 'claim')->require(['claim'])->object('claim')->require(['id', 'outcome']);

        return ['id' => $claim->string('id', Reader::UUID), 'outcome' => $claim->nullableEnum('outcome', PayClaim::OUTCOMES)];
    }

    public function starsLink(Actor $actor, string $ref): PayOrder
    {
        return $this->order($this->expect($this->client->post('/orders/'.self::ref($ref).'/stars-link', [], $actor), [200], self::TRANSITION_CODES));
    }

    public function account(Actor $actor): PayAccount
    {
        return PayAccount::from(Reader::pay($this->expect($this->client->get('/account', [], $actor), [200], [])->json, 'account'));
    }

    /** @return PayPage<PayOrderSummary> */
    public function accountOrders(Actor $actor, ?string $after, int $limit = self::PAGE_SIZE): PayPage
    {
        return PayPage::from($this->page('/account/orders', [], $after, $limit, $actor), PayOrderSummary::from(...));
    }

    /** @return PayPage<PayCreditEntry> */
    public function accountCredit(Actor $actor, ?string $after, int $limit = self::PAGE_SIZE): PayPage
    {
        return PayPage::from($this->page('/account/credit', [], $after, $limit, $actor), PayCreditEntry::from(...));
    }

    public function eraseCheck(Actor $actor, string $userId): PayEraseCheck
    {
        return PayEraseCheck::from(Reader::pay($this->expect($this->client->get('/accounts/'.self::uuid($userId).'/erase-check', [], $actor), [200], [])->json, 'erase'));
    }

    public function erase(Actor $actor, string $userId): void
    {
        $this->expect($this->client->post('/accounts/'.self::uuid($userId).'/erase', [], $actor), [204], ['payment_pending']);
    }

    public function freeze(Actor $actor, string $userId, string $reason, bool $frozen): bool
    {
        $response = $this->expect(
            $this->client->post('/accounts/'.self::uuid($userId).($frozen ? '/freeze' : '/unfreeze'), ['reason' => $reason], $actor),
            [200],
            [],
        );

        return Reader::pay($response->json, 'freeze')->require(['frozen'])->bool('frozen');
    }

    public function overview(Actor $actor): PayOverview
    {
        return PayOverview::from(Reader::pay($this->expect($this->client->get('/admin/overview', [], $actor), [200], [])->json, 'overview'));
    }

    public function health(Actor $actor): PayHealth
    {
        $invariants = $this->overview($actor)->invariants;

        return PayHealth::from(Reader::pay($this->expect($this->client->get('/admin/health', [], $actor), [200], [])->json, 'health'), $invariants);
    }

    /** @return PayPage<PayOrderSummary> */
    public function adminOrders(Actor $actor, ?string $state, ?string $after): PayPage
    {
        return PayPage::from(
            $this->page('/admin/orders', $state === null ? [] : ['state' => self::closed($state, PayOrder::STATES)], $after, self::PAGE_SIZE, $actor),
            static fn (Reader $item): PayOrderSummary => PayOrderSummary::from($item, true),
        );
    }

    /** @return array{order: PayOrder, refundAllowed: bool} */
    public function adminOrder(Actor $actor, string $ref): array
    {
        $order = PayOrder::detail(Reader::pay($this->expect($this->client->get('/admin/orders/'.self::ref($ref), [], $actor), [200], [])->json, 'order'));

        return ['order' => $order, 'refundAllowed' => $order->state === 'fulfilled' && $order->method === 'crypto'];
    }

    /** @param array{network: string, asset: string, amount: string, txid: string, reason: string} $refund */
    public function refundOrder(Actor $actor, string $ref, array $refund): PayOrder
    {
        $response = $this->expect($this->client->post('/admin/orders/'.self::ref($ref).'/refund', $refund, $actor), [200], self::ADMIN_CODES);

        return PayOrder::from(Reader::pay($response->json, 'order')->require(['order'])->object('order'), true);
    }

    /** @return PayPage<PayAdminTransfer> */
    public function transfers(Actor $actor, ?string $state, ?string $after): PayPage
    {
        return PayPage::from(
            $this->page('/admin/transfers', $state === null ? [] : ['state' => self::closed($state, self::TRANSFER_STATES)], $after, self::PAGE_SIZE, $actor),
            PayAdminTransfer::from(...),
        );
    }

    public function transfer(Actor $actor, string $id): PayAdminTransfer
    {
        return PayAdminTransfer::detail(Reader::pay($this->expect($this->client->get('/admin/transfers/'.self::uuid($id), [], $actor), [200], [])->json, 'transfer'));
    }

    /** @return PayPage<PayReviewItem> */
    public function reviews(Actor $actor, string $state, ?string $after): PayPage
    {
        return PayPage::from(
            $this->page('/admin/review', ['state' => self::closed($state, self::REVIEW_STATES)], $after, self::PAGE_SIZE, $actor),
            PayReviewItem::from(...),
        );
    }

    public function review(Actor $actor, string $id): PayReviewItem
    {
        $response = $this->expect($this->client->get('/admin/review/'.self::uuid($id), [], $actor), [200], []);

        return PayReviewItem::from(Reader::pay($response->json, 'review')->require(['item'])->object('item'));
    }

    /** @param array<string, mixed> $resolution */
    public function resolve(Actor $actor, string $id, array $resolution): PayReviewItem
    {
        $response = $this->expect($this->client->post('/admin/review/'.self::uuid($id).'/resolve', $resolution, $actor), [200], self::ADMIN_CODES);

        return PayReviewItem::from(Reader::pay($response->json, 'review')->require(['item'])->object('item'));
    }

    /** @return PayPage<PayStarsPayment> */
    public function starsPayments(Actor $actor, ?string $after): PayPage
    {
        return PayPage::from($this->page('/admin/stars', [], $after, self::PAGE_SIZE, $actor), PayStarsPayment::from(...));
    }

    /** @return array{payment: PayStarsPayment, refundAllowed: bool} */
    public function starsPayment(Actor $actor, string $id): array
    {
        $r = Reader::pay($this->expect($this->client->get('/admin/stars/'.self::uuid($id), [], $actor), [200], [])->json, 'stars')->require(['payment']);
        $payment = PayStarsPayment::from($r->object('payment'));

        return ['payment' => $payment, 'refundAllowed' => $payment->state === 'credited' && ($payment->refund === null || $payment->refund->state === 'failed')];
    }

    public function refundStars(Actor $actor, string $id, string $reason): PayStarsPayment
    {
        $response = $this->expect($this->client->post('/admin/stars/'.self::uuid($id).'/refund', ['reason' => $reason], $actor), [202], self::ADMIN_CODES);

        return PayStarsPayment::from(Reader::pay($response->json, 'stars')->require(['payment'])->object('payment'));
    }

    /** @return PayPage<PayLedgerTxn> */
    public function ledger(Actor $actor, ?string $after): PayPage
    {
        return PayPage::from($this->page('/admin/ledger', [], $after, self::PAGE_SIZE, $actor), PayLedgerTxn::from(...));
    }

    /** @return array{ok: bool, violations: int} */
    public function verifyInvariants(Actor $actor): array
    {
        $r = Reader::pay($this->expect($this->client->post('/admin/invariants/verify', [], $actor), [200], self::ADMIN_CODES)->json, 'invariants')
            ->require(['ok', 'violations']);
        $ok = $r->bool('ok');
        $violations = count($r->list('violations', 10_000));
        if ($ok !== ($violations === 0)) {
            $r->fail('violations');
        }

        return ['ok' => $ok, 'violations' => $violations];
    }

    /** @return array{current: PayPriceSet, history: list<PayPriceSet>} */
    public function prices(Actor $actor): array
    {
        $r = Reader::pay($this->expect($this->client->get('/admin/prices', [], $actor), [200], [])->json, 'prices')->require(['current', 'history']);

        return ['current' => PayPriceSet::from($r->object('current')), 'history' => array_map(PayPriceSet::from(...), $r->objects('history', 200))];
    }

    /** @param array{rich_usd_cents: int, elite_usd_cents: int, stars_per_usd: int, expected_version: int} $prices */
    public function previewPrices(Actor $actor, PayPriceSet $current, array $prices, string $reason): PayPricePreview
    {
        return PayPricePreview::from(
            Reader::pay($this->expect($this->client->post('/admin/prices/preview', $prices, $actor), [200], self::ADMIN_CODES)->json, 'preview'),
            $current,
            $prices['stars_per_usd'],
            $reason,
        );
    }

    /** @param array{rich_usd_cents: int, elite_usd_cents: int, stars_per_usd: int, expected_version: int, reason: string} $prices */
    public function applyPrices(Actor $actor, array $prices): PayPriceSet
    {
        $response = $this->expect($this->client->post('/admin/prices', $prices, $actor), [201], self::ADMIN_CODES);

        return PayPriceSet::from(Reader::pay($response->json, 'prices')->require(['price_set'])->object('price_set'));
    }

    /** @return list<PayAdminNetwork> */
    public function networks(Actor $actor): array
    {
        $r = Reader::pay($this->expect($this->client->get('/admin/networks', [], $actor), [200], [])->json, 'networks')->require(['networks']);

        return array_map(PayAdminNetwork::from(...), $r->objects('networks', count(Chains::NETWORKS)));
    }

    public function rescan(Actor $actor, string $network, int $from, string $reason): void
    {
        if ($from < 1 || $from > self::MAX_JSON_INTEGER) {
            throw new InvalidArgumentException('Invalid rescan height.');
        }
        $this->expect(
            $this->client->post('/admin/watchers/'.self::closed($network, Chains::NETWORKS).'/rescan', ['from' => $from, 'reason' => $reason], $actor),
            [200],
            self::ADMIN_CODES,
        );
    }

    public function adminAccount(Actor $actor, string $userId): PayAccount
    {
        $response = $this->expect($this->client->get('/admin/accounts/'.self::uuid($userId), [], $actor), [200], []);

        return PayAccount::from(Reader::pay($response->json, 'account')->require(['account'])->object('account'));
    }

    public function setRank(Actor $actor, string $userId, string $rank, string $reason): void
    {
        $this->expect(
            $this->client->post('/admin/accounts/'.self::uuid($userId).'/rank', ['rank' => self::closed($rank, PayAccount::RANKS), 'reason' => $reason], $actor),
            [200],
            self::ADMIN_CODES,
        );
    }

    /** @return PayPage<PayRankRow> */
    public function ranks(Actor $actor, ?string $rank, ?string $after): PayPage
    {
        return PayPage::from(
            $this->page('/admin/ranks', $rank === null ? [] : ['rank' => self::closed($rank, PayOrder::RANKS)], $after, self::PAGE_SIZE, $actor),
            PayRankRow::from(...),
        );
    }

    /** @return array{items: list<ServiceAuditEntry>, next_before: int|null} */
    public function audit(Actor $actor, ?int $before): array
    {
        $query = ['limit' => self::PAGE_SIZE];
        if ($before !== null) {
            $query['before'] = $before;
        }
        $response = $this->expect($this->client->get('/admin/audit', $query, $actor), [200], []);

        return ServiceAuditEntry::page(Reader::pay($response->json, 'audit'), ServiceAuditEntry::PAY_ACTORS, ServiceAuditEntry::PAY_TARGETS);
    }

    /** @return array{ok: bool, checked: int, first_bad_seq: int|null} */
    public function verifyAudit(Actor $actor): array
    {
        return ServiceAuditEntry::verification(Reader::pay($this->expect($this->client->post('/admin/audit/verify', [], $actor), [200], [])->json, 'audit'));
    }

    public function forgetCatalog(): void
    {
        try {
            $this->cache->forget(self::CATALOG_KEY);
        } catch (Throwable $exception) {
            $this->valkey->failed($exception);
        }
    }

    /** @param array<string, string|int> $query */
    private function page(string $path, array $query, ?string $after, int $limit, Actor $actor): Reader
    {
        if ($limit < 1 || $limit > 100) {
            throw new InvalidArgumentException('Invalid page size.');
        }
        $query['limit'] = $limit;
        if ($after !== null) {
            if (preg_match(Reader::CURSOR, $after) !== 1) {
                throw CoreFailure::notFound();
            }
            $query['after'] = $after;
        }
        $response = $this->client->get($path, $query, $actor);
        if ($response->status === 400 && $response->errorCode() === 'invalid_cursor') {
            throw CoreFailure::notFound();
        }

        return Reader::pay($this->expect($response, [200], [])->json, 'page');
    }

    /**
     * @param  list<int>  $success
     * @param  list<string>  $refusals
     */
    private function expect(CoreResponse $response, array $success, array $refusals): CoreResponse
    {
        if (in_array($response->status, $success, true)) {
            return $response;
        }
        if ($response->status === 404) {
            throw CoreFailure::notFound();
        }
        $code = $response->errorCode();
        if ($code !== null && in_array($response->status, self::REFUSABLE, true) && in_array($code, $refusals, true)) {
            throw new ServiceRefusal('pay', $response->status, $code, $response->fieldErrors(), $response->retryAfter());
        }
        if ($response->status === 403) {
            throw CoreFailure::notFound();
        }
        if ($response->status === 503 && $code === 'payments_paused') {
            throw PayUnavailable::paused($response->retryAfter() ?? PayUnavailable::DEFAULT_RETRY_AFTER);
        }
        Log::warning('pay answered outside its contract', ['kind' => 'contract', 'service_status' => $response->status, 'code' => $code ?? '-']);

        throw PayUnavailable::status($response->status);
    }

    private function order(CoreResponse $response): PayOrder
    {
        return PayOrder::from(Reader::pay($response->json, 'order')->require(['order'])->object('order'));
    }

    /** @return array<array-key, mixed>|null */
    private function cachedCatalog(): ?array
    {
        if (! $this->valkey->available()) {
            return null;
        }
        try {
            $cached = $this->cache->get(self::CATALOG_KEY);
        } catch (Throwable $exception) {
            $this->valkey->failed($exception);

            return null;
        }

        return is_array($cached) ? $cached : null;
    }

    /** @param array<string, mixed> $json */
    private function storeCatalog(array $json): void
    {
        if (! $this->valkey->available()) {
            return;
        }
        try {
            $this->cache->put(self::CATALOG_KEY, $json, self::CATALOG_TTL);
        } catch (Throwable $exception) {
            $this->valkey->failed($exception);
        }
    }

    private static function ref(string $ref): string
    {
        if (preg_match(Chains::REF, $ref) !== 1) {
            throw CoreFailure::notFound();
        }

        return $ref;
    }

    private static function uuid(string $id): string
    {
        if (preg_match(Reader::UUID, $id) !== 1) {
            throw CoreFailure::notFound();
        }

        return $id;
    }

    /** @param list<string> $allowed */
    private static function closed(string $value, array $allowed): string
    {
        if (! in_array($value, $allowed, true)) {
            throw CoreFailure::notFound();
        }

        return $value;
    }
}
