<?php

declare(strict_types=1);

namespace App\Http\Controllers\Public;

use App\Auth\ClientIp;
use App\Auth\CurrentUser;
use App\Auth\FormInput;
use App\Auth\Text;
use App\Auth\Throttle;
use App\Auth\ThrottleRule;
use App\Core\Actor;
use App\Core\Ranks;
use App\Http\Controllers\Controller;
use App\Pay\Data\Chains;
use App\Pay\Data\PayInvoice;
use App\Pay\Data\PayNetwork;
use App\Pay\Data\PayOrder;
use App\Pay\Data\PayTransfer;
use App\Pay\PayClient;
use App\Pay\PayUnavailable;
use App\Support\FormClaim;
use App\Support\FormTokens;
use App\Support\Http\JsonErrors;
use App\Support\Internal\ServiceRefusal;
use App\Support\Metrics;
use App\Support\Qr\QrRender;
use App\Telegram\TgClient;
use Illuminate\Http\JsonResponse;
use Illuminate\Http\RedirectResponse;
use Illuminate\Http\Request;
use Illuminate\Http\Response;

final class RanksController extends Controller
{
    public const PRODUCT = 'rich|elite|upgrade';

    public const REF = '[0-9a-hjkmnp-tv-z]{16}';

    public const DASHED_REF = '[0-9a-hjkmnp-tv-z]{4}(-[0-9a-hjkmnp-tv-z]{4}){3}';

    public const CLAIMS_PER_ORDER = 3;

    public const CLAIMS_KEY = 'doxland.order_claims';

    private const LABELS = [
        'method' => 'public.checkout.method',
        'network' => 'public.checkout.network',
        'asset' => 'public.checkout.asset',
        'txid' => 'public.order.claim_txid',
    ];

    private const CHECKOUT_FIELDS = [
        'rank_not_eligible' => 'product',
        'method_unavailable' => 'method',
        'stars_disabled' => 'method',
        'credit_insufficient' => 'method',
        'network_unavailable' => 'network',
        'asset_unavailable' => 'asset',
        'amount_below_minimum' => 'asset',
        'price_unavailable' => 'asset',
        'capacity' => 'asset',
    ];

    public function __construct(
        private readonly PayClient $pay,
        private readonly Ranks $ranks,
        private readonly TgClient $telegram,
        private readonly FormTokens $tokens,
        private readonly Throttle $throttle,
        private readonly Metrics $metrics,
    ) {}

    public function index(Request $request): Response
    {
        $actor = Actor::fromRequest($request);
        $catalog = $this->pay->catalog($actor);

        return response()->view('ranks.index', [
            'tiers' => $this->ranks->tiers($actor),
            'catalog' => $catalog,
            'rank' => $catalog->account?->displayRank(),
            'signedIn' => $actor->isUser(),
            'channelUrl' => $this->telegram->channelUrl(),
        ]);
    }

    public function buy(Request $request, string $product): Response
    {
        $actor = Actor::fromRequest($request);
        $catalog = $this->pay->catalog($actor);

        return response()->view('ranks.buy', [
            'product' => $product,
            'catalog' => $catalog,
            'creditCents' => $catalog->account->creditCents ?? 0,
            'formToken' => $this->tokens->issue('checkout'),
            'networks' => self::networkChoices($catalog->offeredNetworks()),
        ]);
    }

    public function store(Request $request, string $product): RedirectResponse
    {
        $user = CurrentUser::of($request);
        $session = $request->session();
        $token = $request->request->get(FormTokens::FIELD);
        if (! is_string($token) || $this->tokens->check('checkout', $token) === null) {
            return $this->refuse($request, $product, 'form_token', 'form_expired', 'unknown');
        }
        $method = FormInput::choice($request, 'method', PayOrder::METHODS);
        if ($method === null) {
            return $this->refuse($request, $product, 'method', $request->has('method') ? 'invalid' : 'required', 'unknown');
        }
        $blocked = max($this->throttle->attempt(ThrottleRule::Checkout, $user->id), $this->throttle->attempt(ThrottleRule::CheckoutIp, ClientIp::hash($request)));
        if ($blocked > 0) {
            return $this->refuse($request, $product, 'form', 'too_many_orders', $method);
        }
        $network = null;
        $asset = null;
        $useCredit = false;
        if ($method === 'crypto') {
            $network = FormInput::choice($request, 'network', Chains::NETWORKS);
            $asset = FormInput::choice($request, 'asset', Chains::ASSETS);
            if ($network === null) {
                return $this->refuse($request, $product, 'network', 'network_unavailable', $method);
            }
            if ($asset === null || ! Chains::pair($network, $asset)) {
                return $this->refuse($request, $product, 'asset', 'asset_unavailable', $method);
            }
            $useCredit = $request->request->get('use_credit') === '1';
        }

        $claim = $this->tokens->claim('checkout', $token);
        if ($claim->status === FormClaim::DONE && $claim->result !== null) {
            return redirect()->route('ranks.order', ['ref' => $claim->result], 303);
        }
        if ($claim->status !== FormClaim::ACQUIRED) {
            return $this->refuse($request, $product, 'form_token', $claim->status === FormClaim::PENDING ? 'submission_pending' : 'form_expired', $method);
        }
        try {
            $order = $this->pay->createOrder(
                Actor::fromRequest($request),
                $product,
                $method,
                $network,
                $asset,
                $useCredit,
                FormTokens::orderIdempotencyKey((string) $claim->token),
                app()->getLocale(),
            );
        } catch (ServiceRefusal $refusal) {
            $mismatch = $refusal->is('idempotency_key_mismatch');
            $this->tokens->release($claim, ! $mismatch);
            $code = match (true) {
                $mismatch => 'form_expired',
                $refusal->is('validation_failed') => 'invalid',
                $refusal->status === 429 => 'too_many_orders',
                default => $refusal->error,
            };

            return $this->refuse($request, $product, self::CHECKOUT_FIELDS[$code] ?? ($mismatch ? 'form_token' : 'form'), $code, $method);
        } catch (PayUnavailable $unavailable) {
            $this->tokens->release($claim, true);
            $this->metrics->increment('doxland_web_checkout_total', ['method' => $method, 'result' => 'unavailable']);

            throw $unavailable;
        }
        $this->tokens->complete($claim, $order->ref);
        $this->metrics->increment('doxland_web_checkout_total', ['method' => $method, 'result' => 'created']);
        if ($order->state === 'fulfilled') {
            Ranks::forget($session);
        }

        return redirect()->route('ranks.order', ['ref' => $order->ref], 303);
    }

    public function order(Request $request, string $ref): Response
    {
        $actor = Actor::fromRequest($request);
        $order = $this->pay->findOrder($actor, $ref);
        if ($order->state === 'fulfilled') {
            Ranks::forget($request->session());
        }
        $invoice = $order->latestInvoice();
        $remainder = [];
        if ($order->actions->remainder) {
            $remainder = self::networkChoices($this->pay->catalog($actor)->offeredNetworks());
        }

        return response()->view('ranks.order', [
            'order' => $order,
            'invoice' => $invoice,
            'qr' => self::qr($order, $invoice),
            'statusUrl' => route('ranks.order.status', ['ref' => $order->ref], false),
            'remainderNetworks' => $remainder,
            'claims' => $order->actions->claim ? max(0, self::CLAIMS_PER_ORDER - $this->claimsMade($request, $order->ref)) : 0,
        ]);
    }

    public function dashed(string $dashed): RedirectResponse
    {
        return redirect()->route('ranks.order', ['ref' => str_replace('-', '', $dashed)], 301);
    }

    public function status(Request $request, string $ref): JsonResponse
    {
        $user = CurrentUser::of($request);
        $blocked = $this->throttle->attempt(ThrottleRule::OrderStatus, $user->id);
        if ($blocked > 0) {
            return JsonErrors::code(429, 'rate_limited', $blocked);
        }
        $order = $this->pay->findOrder(Actor::fromRequest($request), $ref);
        if ($order->state === 'fulfilled') {
            Ranks::forget($request->session());
        }

        return response()->json(self::statusOf($order), 200, ['Cache-Control' => 'no-store']);
    }

    public function cancel(Request $request, string $ref): RedirectResponse
    {
        if (! FormInput::confirmed($request)) {
            return $this->back($ref, ['confirm' => Text::get('validation.codes.confirm_required')]);
        }
        try {
            $this->pay->cancelOrder(Actor::fromRequest($request), $ref);
        } catch (ServiceRefusal $refusal) {
            return $this->back($ref, ['confirm' => self::message($refusal->error)]);
        }

        return $this->done($request, $ref, Text::get('public.order.cancelled_notice'));
    }

    public function remainder(Request $request, string $ref): RedirectResponse
    {
        $network = FormInput::choice($request, 'network', Chains::NETWORKS);
        $asset = FormInput::choice($request, 'asset', Chains::ASSETS);
        if ($network === null) {
            return $this->back($ref, ['network' => self::message('network_unavailable')]);
        }
        if ($asset === null || ! Chains::pair($network, $asset)) {
            return $this->back($ref, ['asset' => self::message('asset_unavailable')]);
        }
        try {
            $this->pay->remainder(Actor::fromRequest($request), $ref, $network, $asset);
        } catch (ServiceRefusal $refusal) {
            return $this->back($ref, [self::CHECKOUT_FIELDS[$refusal->error] ?? 'network' => self::message($refusal->error)]);
        }

        return $this->done($request, $ref, Text::get('public.order.remainder_notice'));
    }

    public function claim(Request $request, string $ref): RedirectResponse
    {
        $user = CurrentUser::of($request);
        $actor = Actor::fromRequest($request);
        $network = FormInput::choice($request, 'network', Chains::NETWORKS);
        $raw = FormInput::string($request, 'txid', 256);
        $txid = $network === null || $raw === null ? null : Chains::normaliseTxid($network, $raw);
        if ($network === null || $txid === null) {
            return $this->back($ref, ['txid' => self::message('invalid', 'txid')]);
        }
        $order = $this->pay->findOrder($actor, $ref);
        if ($order->latestInvoice()?->network !== $network) {
            return $this->back($ref, ['txid' => self::message('invalid', 'txid')]);
        }
        if ($this->claimsMade($request, $ref) >= self::CLAIMS_PER_ORDER || $this->throttle->attempt(ThrottleRule::OrderClaim, $user->id) > 0) {
            return $this->back($ref, ['txid' => self::message('too_many', 'txid')]);
        }
        try {
            $this->pay->claim($actor, $ref, $network, $txid);
        } catch (ServiceRefusal $refusal) {
            return $this->back($ref, ['txid' => self::message($refusal->is('validation_failed') ? 'invalid' : $refusal->error, 'txid')]);
        }
        $claims = $request->session()->get(self::CLAIMS_KEY);
        $claims = is_array($claims) ? array_filter($claims, is_int(...)) : [];
        $claims[$ref] = ($claims[$ref] ?? 0) + 1;
        $request->session()->put(self::CLAIMS_KEY, array_slice($claims, -20, null, true));

        return $this->done($request, $ref, Text::get('public.order.claim_thanks'));
    }

    public function starsLink(Request $request, string $ref): RedirectResponse
    {
        try {
            $this->pay->starsLink(Actor::fromRequest($request), $ref);
        } catch (ServiceRefusal $refusal) {
            $request->session()->flash('notice', ['type' => 'error', 'text' => self::message($refusal->error)]);
        }

        return redirect()->route('ranks.order', ['ref' => $ref], 303);
    }

    /** @return array{state: string, seconds_left: int, invoice: array{state: string, confirmations: int, needed: int, seen: int}|null, funded_cents: int, due_cents: int, final: bool} */
    public static function statusOf(PayOrder $order): array
    {
        $invoice = $order->latestInvoice();
        $status = null;
        if ($invoice !== null) {
            $live = array_values(array_filter($invoice->transfers, static fn (PayTransfer $transfer): bool => $transfer->state === 'seen' || $transfer->state === 'final'));
            $pending = null;
            foreach ($live as $transfer) {
                if ($transfer->state === 'seen' && ($pending === null || $transfer->firstSeenAt->greaterThan($pending->firstSeenAt))) {
                    $pending = $transfer;
                }
            }
            $status = [
                'state' => $invoice->state,
                'confirmations' => $pending->confirmations ?? 0,
                'needed' => $pending->needed ?? 0,
                'seen' => count($live),
            ];
        }

        return [
            'state' => $order->state,
            'seconds_left' => $order->secondsLeft,
            'invoice' => $status,
            'funded_cents' => $order->funded,
            'due_cents' => $order->due,
            'final' => $order->isFinal(),
        ];
    }

    /**
     * @param  list<PayNetwork>  $networks
     * @return list<array{code: string, name: string, assets: list<string>}>
     */
    public static function networkChoices(array $networks): array
    {
        return array_map(static fn (PayNetwork $network): array => [
            'code' => $network->code,
            'name' => Chains::NAMES[$network->code] ?? $network->code,
            'assets' => array_map(static fn ($asset): string => $asset->code, $network->enabledAssets()),
        ], $networks);
    }

    public static function qr(PayOrder $order, ?PayInvoice $invoice): ?QrRender
    {
        if ($order->state !== 'open' || $order->secondsLeft <= 0) {
            return null;
        }
        if ($order->method === 'crypto' && $invoice !== null && $invoice->isLive()) {
            return QrRender::payment($invoice->paymentUri ?? $invoice->address);
        }
        if ($order->method === 'stars' && $order->stars?->link !== null) {
            return QrRender::encode($order->stars->link);
        }

        return null;
    }

    public static function message(string $code, ?string $field = null): string
    {
        $code = match (true) {
            $code === 'idempotency_key_mismatch' => 'form_expired',
            $code === 'validation_failed', preg_match('/\A[a-z_]{1,64}\z/', $code) !== 1 => 'invalid',
            default => $code,
        };
        $key = 'validation.codes.'.$code;
        $label = $field !== null && isset(self::LABELS[$field]) ? self::LABELS[$field] : null;

        return Text::get($key, $label === null ? [] : ['field' => Text::get($label)]);
    }

    private function claimsMade(Request $request, string $ref): int
    {
        $claims = $request->session()->get(self::CLAIMS_KEY);
        $count = is_array($claims) ? ($claims[$ref] ?? 0) : 0;

        return is_int($count) ? $count : 0;
    }

    private function refuse(Request $request, string $product, string $field, string $code, string $method): RedirectResponse
    {
        $this->metrics->increment('doxland_web_checkout_total', ['method' => $method, 'result' => preg_match('/\A[a-z_]{1,48}\z/', $code) === 1 ? $code : 'invalid']);
        $old = [];
        foreach (['method', 'network', 'asset', 'use_credit'] as $key) {
            $value = $request->request->get($key);
            if (is_string($value) && mb_strlen($value, '8bit') <= 16) {
                $old[$key] = $value;
            }
        }

        return redirect()->route('ranks.buy', ['product' => $product], 303)->withInput($old)->withErrors([$field => self::message($code, $field)]);
    }

    /** @param array<string, string> $errors */
    private function back(string $ref, array $errors): RedirectResponse
    {
        return redirect()->route('ranks.order', ['ref' => $ref], 303)->withInput()->withErrors($errors);
    }

    private function done(Request $request, string $ref, string $message): RedirectResponse
    {
        $request->session()->flash('notice', ['type' => 'ok', 'text' => $message]);

        return redirect()->route('ranks.order', ['ref' => $ref], 303);
    }
}
