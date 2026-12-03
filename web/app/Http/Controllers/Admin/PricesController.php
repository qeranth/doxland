<?php

declare(strict_types=1);

namespace App\Http\Controllers\Admin;

use App\Auth\AdminAudit;
use App\Auth\FormInput;
use App\Auth\MoneyGate;
use App\Auth\Text;
use App\Core\Admin\Moderation;
use App\Pay\Data\PayPriceSet;
use App\Pay\PayClient;
use App\Support\Internal\ServiceRefusal;
use App\Support\ValkeyHealth;
use Carbon\CarbonImmutable;
use Illuminate\Contracts\Cache\Repository as Cache;
use Illuminate\Contracts\Redis\Factory as RedisFactory;
use Illuminate\Contracts\Session\Session;
use Illuminate\Http\RedirectResponse;
use Illuminate\Http\Request;
use Illuminate\View\View;
use Throwable;

final class PricesController extends AdminController
{
    public const SESSION_KEY = 'doxland.price_previews';

    public const MAX_PREVIEWS = 2;

    public const TTL = 600;

    public const TOKEN = '/\A[A-Za-z0-9_-]{43}\z/';

    private const USD = '/\A([0-9]{1,4})\.([0-9]{2})\z/';

    private const FIELDS = ['rich_usd_cents' => 'rich_usd', 'elite_usd_cents' => 'elite_usd', 'stars_per_usd' => 'stars_per_usd'];

    public function __construct(
        Moderation $moderation,
        AdminAudit $audit,
        Cache $cache,
        ValkeyHealth $valkey,
        private readonly PayClient $pay,
        private readonly MoneyGate $gate,
        private readonly RedisFactory $redis,
    ) {
        parent::__construct($moderation, $audit, $cache, $valkey);
    }

    public function index(Request $request): View
    {
        $prices = $this->pay->prices($this->actor($request));

        return $this->page('admin.payments.prices', [
            'current' => $prices['current'],
            'history' => $prices['history'],
            'usernames' => self::usernames(array_map(static fn (PayPriceSet $set): ?string => $set->createdBy, [$prices['current'], ...$prices['history']])),
        ], $request);
    }

    public function preview(Request $request): RedirectResponse
    {
        $back = static fn (array $errors): RedirectResponse => redirect()->route('admin.payments.prices', [], 303)
            ->withInput($request->only(['rich_usd', 'elite_usd', 'stars_per_usd', 'reason']))
            ->withErrors($errors);
        $rich = self::cents(FormInput::string($request, 'rich_usd', 16) ?? '');
        $elite = self::cents(FormInput::string($request, 'elite_usd', 16) ?? '');
        $stars = FormInput::string($request, 'stars_per_usd', 8);
        $reason = $this->reason($request);
        $errors = [];
        if ($rich === null || $rich < 100 || $rich > 100_000) {
            $errors['rich_usd'] = Text::get('validation.codes.invalid', ['field' => Text::get('admin.payments.prices.rich')]);
        }
        if ($elite === null || $elite < 200 || $elite > 200_000) {
            $errors['elite_usd'] = Text::get('validation.codes.invalid', ['field' => Text::get('admin.payments.prices.elite')]);
        }
        if ($stars === null || preg_match('/\A[1-9][0-9]{1,2}\z/', $stars) !== 1 || (int) $stars < 50 || (int) $stars > 500) {
            $errors['stars_per_usd'] = Text::get('validation.codes.invalid', ['field' => Text::get('admin.payments.prices.stars_per_usd')]);
        }
        if ($reason === null) {
            $errors['reason'] = Text::get('admin.errors.reason_and_confirm');
        }
        if ($errors === [] && $rich !== null && $elite !== null && $elite < $rich + 100) {
            $errors['elite_usd'] = Text::get('validation.codes.elite_not_above_rich');
        }
        if ($errors !== [] || $rich === null || $elite === null || $stars === null || $reason === null) {
            return $back($errors);
        }
        $actor = $this->actor($request);
        $current = $this->pay->prices($actor)['current'];
        $prices = [
            'rich_usd_cents' => $rich,
            'elite_usd_cents' => $elite,
            'stars_per_usd' => (int) $stars,
            'expected_version' => $current->version,
        ];
        try {
            $this->pay->previewPrices($actor, $current, $prices, $reason);
        } catch (ServiceRefusal $refusal) {
            return $back(self::refusalErrors($refusal));
        }
        $token = rtrim(strtr(base64_encode(random_bytes(32)), '+/', '-_'), '=');
        $this->store($request->session(), $token, $prices + ['reason' => $reason, 'created_at' => CarbonImmutable::now()->getTimestamp()]);

        return redirect()->route('admin.payments.prices.preview.show', ['token' => $token], 303);
    }

    public function showPreview(Request $request, string $token): View
    {
        $entry = self::entry($request->session(), $token) ?? abort(404);
        $actor = $this->actor($request);

        return $this->page('admin.payments.price-preview', [
            'preview' => $this->pay->previewPrices($actor, $this->pay->prices($actor)['current'], self::prices($entry), $entry['reason']),
            'token' => $token,
        ], $request);
    }

    public function apply(Request $request, string $token): RedirectResponse
    {
        $session = $request->session();
        $entry = self::entry($session, $token);
        if ($entry === null) {
            return $this->fail('admin.payments.prices', [], Text::get('admin.payments.prices.expired'));
        }
        $back = static fn (array $errors): RedirectResponse => redirect()->route('admin.payments.prices.preview.show', ['token' => $token], 303)->withErrors($errors);
        if (! FormInput::confirmed($request)) {
            return $back(['action' => Text::get('validation.codes.confirm_required')]);
        }
        $refused = $this->gate->refuse($request);
        if ($refused !== null) {
            return $back($refused);
        }
        if (! $this->claim($token)) {
            return $this->fail('admin.payments.prices', [], Text::get('admin.payments.prices.already_applied'));
        }
        try {
            $set = $this->pay->applyPrices($this->actor($request), self::prices($entry) + ['reason' => $entry['reason']]);
        } catch (ServiceRefusal $refusal) {
            $this->forget($session, $token);

            return $this->fail('admin.payments.prices', [], implode(' ', self::refusalErrors($refusal)));
        }
        $this->forget($session, $token);
        $this->pay->forgetCatalog();
        $this->record($request, 'pay.price.set', 'price_set', (string) $set->version, [
            'rich_usd_cents' => $set->richUsdCents,
            'elite_usd_cents' => $set->eliteUsdCents,
            'stars_per_usd' => $set->starsPerUsd,
            'reason' => $entry['reason'],
        ]);

        return $this->done($request, 'admin.payments.prices', [], Text::get('admin.payments.prices.applied', ['version' => $set->version]));
    }

    public static function cents(string $usd): ?int
    {
        return preg_match(self::USD, trim($usd), $match) === 1 ? (int) $match[1] * 100 + (int) $match[2] : null;
    }

    /** @return array<string, string> */
    private static function refusalErrors(ServiceRefusal $refusal): array
    {
        $code = PaymentOrdersController::adminCode($refusal);
        $field = match ($code) {
            'elite_not_above_rich' => 'elite_usd',
            'stars_too_high', 'stars_margin_low' => 'stars_per_usd',
            default => 'action',
        };
        if ($refusal->is('validation_failed')) {
            foreach (self::FIELDS as $remote => $local) {
                if (isset($refusal->fields[$remote])) {
                    return [$local => Text::get('validation.codes.invalid', ['field' => Text::get('admin.payments.prices.'.str_replace('_usd', '', $local))])];
                }
            }
        }

        return [$field => Text::get('validation.codes.'.$code, ['field' => Text::get('admin.payments.prices.stars_per_usd')])];
    }

    /**
     * @param  array{rich_usd_cents: int, elite_usd_cents: int, stars_per_usd: int, expected_version: int, reason: string, created_at: int}  $entry
     * @return array{rich_usd_cents: int, elite_usd_cents: int, stars_per_usd: int, expected_version: int}
     */
    private static function prices(array $entry): array
    {
        return [
            'rich_usd_cents' => $entry['rich_usd_cents'],
            'elite_usd_cents' => $entry['elite_usd_cents'],
            'stars_per_usd' => $entry['stars_per_usd'],
            'expected_version' => $entry['expected_version'],
        ];
    }

    private function claim(string $token): bool
    {
        if (! $this->valkey->available()) {
            return false;
        }
        try {
            $set = $this->redis->connection()->command('set', ['price-apply:'.hash('sha256', $token), 'used', 'EX', self::TTL * 2, 'NX']);
        } catch (Throwable $exception) {
            $this->valkey->failed($exception);

            return false;
        }

        return $set !== null && $set !== false;
    }

    /** @return array{rich_usd_cents: int, elite_usd_cents: int, stars_per_usd: int, expected_version: int, reason: string, created_at: int}|null */
    private static function entry(Session $session, string $token): ?array
    {
        if (preg_match(self::TOKEN, $token) !== 1) {
            return null;
        }

        return self::entries($session)[hash('sha256', $token)] ?? null;
    }

    /** @param array{rich_usd_cents: int, elite_usd_cents: int, stars_per_usd: int, expected_version: int, reason: string, created_at: int} $entry */
    private function store(Session $session, string $token, array $entry): void
    {
        $entries = self::entries($session);
        $entries[hash('sha256', $token)] = $entry;
        uasort($entries, static fn (array $a, array $b): int => $a['created_at'] <=> $b['created_at']);
        $session->put(self::SESSION_KEY, array_slice($entries, -self::MAX_PREVIEWS, null, true));
    }

    private function forget(Session $session, string $token): void
    {
        $entries = self::entries($session);
        unset($entries[hash('sha256', $token)]);
        $session->put(self::SESSION_KEY, $entries);
    }

    /** @return array<string, array{rich_usd_cents: int, elite_usd_cents: int, stars_per_usd: int, expected_version: int, reason: string, created_at: int}> */
    private static function entries(Session $session): array
    {
        $stored = $session->get(self::SESSION_KEY);
        if (! is_array($stored)) {
            return [];
        }
        $now = CarbonImmutable::now()->getTimestamp();
        $entries = [];
        foreach ($stored as $hash => $entry) {
            if (! is_string($hash) || preg_match('/\A[0-9a-f]{64}\z/', $hash) !== 1 || ! is_array($entry)) {
                continue;
            }
            $rich = $entry['rich_usd_cents'] ?? null;
            $elite = $entry['elite_usd_cents'] ?? null;
            $stars = $entry['stars_per_usd'] ?? null;
            $version = $entry['expected_version'] ?? null;
            $reason = $entry['reason'] ?? null;
            $created = $entry['created_at'] ?? null;
            if (is_int($rich) && is_int($elite) && is_int($stars) && is_int($version) && $version >= 1 && is_string($reason) && $reason !== ''
                && is_int($created) && $created <= $now + 60 && $now - $created <= self::TTL) {
                $entries[$hash] = [
                    'rich_usd_cents' => $rich,
                    'elite_usd_cents' => $elite,
                    'stars_per_usd' => $stars,
                    'expected_version' => $version,
                    'reason' => $reason,
                    'created_at' => $created,
                ];
            }
        }

        return array_slice($entries, -self::MAX_PREVIEWS, null, true);
    }
}
