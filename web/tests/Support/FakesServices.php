<?php

declare(strict_types=1);

namespace Tests\Support;

use App\Core\Data\SocialCodes;
use App\Core\Signer;
use Closure;
use GuzzleHttp\Promise\PromiseInterface;
use Illuminate\Http\Client\Factory;
use Illuminate\Http\Client\Request;
use Illuminate\Http\Client\ResponseSequence;
use Illuminate\Support\Facades\Http;

trait FakesServices
{
    public const PAY = 'http://127.0.0.1:21100';

    public const TG = 'http://127.0.0.1:21110';

    public const PAY_KEY_HEX = '606162636465666768696a6b6c6d6e6f707172737475767778797a7b7c7d7e7f';

    public const TG_KEY_HEX = '808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9f';

    private const UUID = '([0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12})';

    /** @var array<string, PromiseInterface|ResponseSequence|Closure(Request): PromiseInterface> */
    private array $payRoutes = [];

    /** @var array<string, PromiseInterface|ResponseSequence|Closure(Request): PromiseInterface> */
    private array $tgRoutes = [];

    /** @var array<string, PromiseInterface|ResponseSequence|Closure(Request): PromiseInterface> */
    private array $coreServiceRoutes = [];

    protected function configureServices(): void
    {
        config([
            'doxland.pay.key_id' => 'web-1',
            'doxland.pay.key' => self::PAY_KEY_HEX,
            'doxland.pay.internal_url' => self::PAY,
            'doxland.tg.key_id' => 'web-1',
            'doxland.tg.key' => self::TG_KEY_HEX,
            'doxland.tg.internal_url' => self::TG,
            'doxland.tg.bot_username' => 'doxlandnet_bot',
            'doxland.tg.channel_username' => 'doxlandnet',
        ]);
    }

    /** @param PromiseInterface|ResponseSequence|Closure(Request): PromiseInterface $response */
    protected function pay(string $route, PromiseInterface|ResponseSequence|Closure $response): void
    {
        $this->payRoutes[$route] = $response;
    }

    /** @param PromiseInterface|ResponseSequence|Closure(Request): PromiseInterface $response */
    protected function tg(string $route, PromiseInterface|ResponseSequence|Closure $response): void
    {
        $this->tgRoutes[$route] = $response;
    }

    /** @param PromiseInterface|ResponseSequence|Closure(Request): PromiseInterface $response */
    protected function coreService(string $route, PromiseInterface|ResponseSequence|Closure $response): void
    {
        $this->coreServiceRoutes[$route] = $response;
    }

    protected function serviceResponse(Request $request): ?PromiseInterface
    {
        $port = parse_url($request->url(), PHP_URL_PORT);
        $path = (string) parse_url($request->url(), PHP_URL_PATH);
        $key = $request->method().' '.mb_substr($path, mb_strlen('/internal/v1'));
        $routes = match ($port) {
            21100 => $this->payRoutes,
            21110 => $this->tgRoutes,
            default => $this->coreServiceRoutes,
        };
        $hit = $routes[$key] ?? null;
        if ($hit instanceof ResponseSequence) {
            $next = $hit($request);

            return $next instanceof PromiseInterface ? $next : null;
        }
        if ($hit !== null) {
            return $hit instanceof Closure ? $hit($request) : $hit;
        }
        $default = self::serviceDefault(is_int($port) ? $port : 0, $key, $request);
        if ($default === null && ($port === 21100 || $port === 21110)) {
            return Http::response(['error' => ['code' => 'not_found', 'message' => 'x']], 404);
        }

        return $default;
    }

    protected static function signedFor(Request $request, string $service): bool
    {
        $url = parse_url($request->url());
        $key = hex2bin($service === 'pay' ? self::PAY_KEY_HEX : self::TG_KEY_HEX);
        $header = static function (string $name) use ($request): string {
            $value = $request->header($name)[0] ?? '';

            return is_string($value) ? $value : '';
        };

        return is_string($key) && hash_equals(hash_hmac('sha256', Signer::canonicalString(
            $request->method(),
            (string) ($url['path'] ?? ''),
            Signer::canonicalQuery((string) ($url['query'] ?? '')),
            $header('X-Doxland-Timestamp'),
            $header('X-Doxland-Nonce'),
            $header('X-Doxland-Key-Id'),
            $header('X-Doxland-Actor'),
            $header('X-Doxland-Actor-Name'),
            $header('X-Doxland-Client-Ip'),
            $request->body(),
            $service === 'pay' ? Signer::PAY_ALGORITHM : Signer::TG_ALGORITHM,
        ), $key), $header('X-Doxland-Signature'));
    }

    /** @return array<string, mixed> */
    protected static function bodyOf(Request $request): array
    {
        $decoded = json_decode($request->body(), true, 64, JSON_THROW_ON_ERROR);
        $out = [];
        foreach (is_array($decoded) ? $decoded : [] as $key => $value) {
            $out[(string) $key] = $value;
        }

        return $out;
    }

    /**
     * @return list<Request>
     *
     * @phpstan-impure
     */
    protected function serviceRequests(string $service, string $route): array
    {
        [$method, $suffix] = explode(' ', $route, 2);
        $base = match ($service) {
            'pay' => self::PAY,
            'tg' => self::TG,
            default => 'http://127.0.0.1:21091',
        };
        $sent = [];
        foreach ($this->app->make(Factory::class)->recorded() as [$request]) {
            if ($request instanceof Request && $request->method() === $method && str_starts_with($request->url(), $base.'/internal/v1'.$suffix)
                && (string) parse_url($request->url(), PHP_URL_PATH) === '/internal/v1'.$suffix) {
                $sent[] = $request;
            }
        }

        return $sent;
    }

    /** @return list<array<string, mixed>> */
    protected static function tiers(): array
    {
        $quota = static fn (int $q, int $w, int $b): array => ['q' => $q, 'w' => $w, 'b' => $b];
        $api = static fn (int $factor): array => [
            'paste_create' => $quota([120, 300, 600][$factor], 3600, [20, 40, 60][$factor]),
            'paste_read' => $quota([600, 900, 1200][$factor], 60, [120, 180, 240][$factor]),
            'list' => $quota([120, 180, 240][$factor], 60, [40, 60, 80][$factor]),
            'search' => $quota([30, 45, 60][$factor], 60, [10, 15, 20][$factor]),
            'paste_edit' => $quota([60, 90, 120][$factor], 3600, [10, 15, 20][$factor]),
        ];
        $all = ['never', '10m', '1h', '1d', '1w', '1M', '1y'];

        return [
            ['tier' => 'guest', 'content_bytes' => 524_288, 'expiries' => ['10m', '1h', '1d', '1w', '1M'], 'default_expiry' => '1M', 'pow' => 'required',
                'paste_create' => $quota(20, 3600, 5), 'revisions' => 0, 'collections' => 0, 'collection_items' => 0, 'api' => null, 'bio_chars' => 0, 'pins' => 0],
            ['tier' => 'user', 'content_bytes' => 1_048_576, 'expiries' => ['10m', '1h', '1d', '1w', '1M', '1y'], 'default_expiry' => '1y', 'pow' => 'required',
                'paste_create' => $quota(60, 3600, 10), 'revisions' => 20, 'collections' => 20, 'collection_items' => 100, 'api' => $api(0), 'bio_chars' => 0, 'pins' => 0],
            ['tier' => 'rich', 'content_bytes' => 1_572_864, 'expiries' => $all, 'default_expiry' => 'never', 'pow' => 'none',
                'paste_create' => $quota(150, 3600, 25), 'revisions' => 50, 'collections' => 50, 'collection_items' => 250, 'api' => $api(1), 'bio_chars' => 0, 'pins' => 0],
            ['tier' => 'elite', 'content_bytes' => 2_097_152, 'expiries' => $all, 'default_expiry' => 'never', 'pow' => 'none',
                'paste_create' => $quota(300, 3600, 50), 'revisions' => 100, 'collections' => 100, 'collection_items' => 500, 'api' => $api(2), 'bio_chars' => 500, 'pins' => 5],
        ];
    }

    protected function useRank(?string $rank): void
    {
        $index = match ($rank) {
            'rich' => 2,
            'elite' => 3,
            default => 1,
        };
        $this->coreService('GET /account/limits', Http::response(['rank' => $rank, 'tier' => self::tiers()[$index]]));
    }

    private static function serviceDefault(int $port, string $key, Request $request): ?PromiseInterface
    {
        $uuid = self::UUID;
        if ($port === 21091 && $key === 'GET /ranks/limits') {
            return Http::response(['tiers' => self::tiers()]);
        }
        $social = self::socialDefault($port, $key);
        if ($social !== null) {
            return $social;
        }
        if ($port === 21091 && $key === 'POST /users/directory') {
            $body = json_decode($request->body(), true);
            $version = is_array($body) && is_int($body['version'] ?? null) ? $body['version'] : 1;

            return Http::response(['applied' => true, 'version' => $version]);
        }
        if ($port === 21091 && $key === 'POST /events/revoke') {
            return Http::response('', 204);
        }
        if ($port === 21091 && $key === 'GET /account/limits') {
            return Http::response(['rank' => null, 'tier' => self::tiers()[1]]);
        }
        if ($port === 21091 && preg_match('#\AGET /users/'.$uuid.'/profile\z#', $key, $match) === 1) {
            return Http::response(['user_id' => $match[1], 'rank' => null, 'bio' => null, 'pins' => []]);
        }
        if ($port === 21091 && $key === 'POST /ranks/lookup') {
            $body = json_decode($request->body(), true);
            $ids = is_array($body) && is_array($body['user_ids'] ?? null) ? $body['user_ids'] : [];

            return Http::response(['ranks' => (object) array_fill_keys(array_values(array_filter($ids, is_string(...))), null)]);
        }
        if ($port === 21091 && preg_match('#\AGET /mod/channel/users/'.$uuid.'\z#', $key) === 1) {
            return Http::response(['restriction' => null]);
        }
        if ($port === 21100 && preg_match('#\APOST /accounts/'.$uuid.'/(freeze|unfreeze)\z#', $key, $match) === 1) {
            return Http::response(['frozen' => $match[2] === 'freeze']);
        }
        if ($port === 21100 && preg_match('#\AGET /accounts/'.$uuid.'/erase-check\z#', $key) === 1) {
            return Http::response(['blocking' => false, 'credit_cents' => 0, 'open_orders' => 0]);
        }
        if (($port === 21100 && preg_match('#\APOST /accounts/'.$uuid.'/erase\z#', $key) === 1)
            || ($port === 21110 && preg_match('#\APOST /users/'.$uuid.'/erase\z#', $key) === 1)) {
            return Http::response('', 204);
        }
        if ($port === 21100 && preg_match('#\AGET /admin/accounts/'.$uuid.'\z#', $key) === 1) {
            return Http::response(['account' => ['rank' => null, 'version' => 0, 'grants' => [], 'credit_cents' => 0, 'open_orders' => 0, 'frozen' => false]]);
        }
        if ($port === 21100 && $key === 'POST /admin/audit/verify') {
            return Http::response(['ok' => true, 'checked' => 0, 'first_bad_seq' => null]);
        }
        if ($port === 21110 && $key === 'POST /audit/verify') {
            return Http::response(['ok' => true, 'checked' => 0, 'first_bad_seq' => null]);
        }
        if ($port === 21110 && preg_match('#\AGET /links/'.$uuid.'\z#', $key) === 1) {
            return Http::response(['linked' => false, 'username' => null, 'handle_shown' => false, 'hidden' => false, 'method' => null, 'linked_at' => null, 'pending' => null]);
        }

        return null;
    }

    private static function socialDefault(int $port, string $key): ?PromiseInterface
    {
        if ($port !== 21091) {
            return null;
        }
        $uuid = self::UUID;
        $empty = ['items' => [], 'next' => null];

        return match (true) {
            $key === 'GET /account/summary' => Http::response(['pastes' => 0, 'saved' => 0, 'collections' => 0]),
            $key === 'GET /notifications/prefs' => Http::response(['site' => SocialCodes::SITE_DEFAULTS, 'telegram' => SocialCodes::TELEGRAM_DEFAULTS, 'telegram_linked' => false]),
            $key === 'GET /me/counts' => Http::response(['notifications' => 0, 'messages' => 0, 'groups' => 0, 'friend_requests' => 0, 'crew_requests' => 0]),
            $key === 'GET /notifications', $key === 'GET /me/blocks', $key === 'GET /discover/recent', $key === 'GET /discover/following',
            $key === 'GET /contests' => Http::response($empty),
            $key === 'GET /discover/home' => Http::response(['recent' => [], 'trending' => [], 'best' => [], 'contest' => null]),
            preg_match('#\AGET /users/'.$uuid.'/relation\z#', $key) === 1 => Http::response(['following' => false, 'blocked' => false]),
            preg_match('#\AGET /users/'.$uuid.'/badges\z#', $key) === 1 => Http::response(['items' => []]),
            preg_match('#\AGET /pastes/[0-9A-Za-z]{12}/similar\z#', $key) === 1 => Http::response(['items' => []]),
            preg_match('#\AGET /(mod/contests|contests)/[0-9a-z-]+\z#', $key) === 1,
            $key === 'GET /contests/current', $key === 'GET /discover/random' => Http::response(['error' => ['code' => 'not_found', 'message' => 'x']], 404),
            $key === 'GET /mod/photos', $key === 'GET /mod/crews', $key === 'GET /dm/conversations', $key === 'GET /dm/requests' => Http::response($empty),
            $key === 'GET /dm/unread' => Http::response(['conversations' => 0, 'requests' => 0]),
            $key === 'GET /dm/settings' => Http::response(['who' => 'following']),
            $key === 'GET /dm/identity' => Http::response(['identity' => null]),
            $key === 'GET /account/crew' => Http::response(['crew' => null, 'invites' => [], 'request' => null, 'invites_enabled' => true]),
            $key === 'GET /account/style' => Http::response(['colour' => null, 'effect' => 'none']),
            $key === 'GET /uploads/allowance' => Http::response(['photos_left' => 40, 'slots_left' => 80]),
            default => null,
        };
    }
}
