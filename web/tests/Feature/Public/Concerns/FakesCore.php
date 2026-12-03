<?php

declare(strict_types=1);

namespace Tests\Feature\Public\Concerns;

use App\Models\User;
use App\Support\FormTokens;
use App\Support\MaskedTokens;
use Closure;
use GuzzleHttp\Promise\PromiseInterface;
use Illuminate\Http\Client\Factory;
use Illuminate\Http\Client\Request;
use Illuminate\Support\Facades\Http;
use Illuminate\Support\Sleep;
use Tests\Support\BuildsDocuments;
use Tests\Support\FakesServices;

trait FakesCore
{
    use BuildsDocuments;
    use FakesServices;

    public const KEY_HEX = '000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f';

    public const PEPPER_HEX = '404142434445464748494a4b4c4d4e4f505152535455565758595a5b5c5d5e5f';

    public const CORE = 'http://127.0.0.1:21091';

    /** @var array<string, PromiseInterface|Closure(Request): PromiseInterface> */
    private array $coreRoutes = [];

    protected function setUpFakesCore(): void
    {
        config([
            'doxland.core.key_id' => 'web-1',
            'doxland.core.key' => self::KEY_HEX,
            'doxland.core.internal_url' => self::CORE,
            'doxland.ip_pepper' => self::PEPPER_HEX,
            'doxland.contact_email' => 'abuse@doxland.test',
        ]);
        $this->configureServices();
        Sleep::fake();
        Http::preventStrayRequests();
        $this->withoutVite();
        $this->coreRoutes = [
            'GET /stats' => Http::response(['active_pastes' => 48213, 'pastes_last_24h' => 312]),
            'GET /languages' => Http::response(['languages' => [
                ['id' => 'text', 'name' => 'Plain text'],
                ['id' => 'python', 'name' => 'Python'],
                ['id' => 'rust', 'name' => 'Rust'],
            ]]),
            'POST /pow/challenge' => Http::response([
                'challenge' => 'v1.paste.18.1793427200.AQIDBAUGBwgJCgsMDQ4PEA.'.str_repeat('A', 43),
                'bits' => 18,
                'expires_at' => '2026-10-31T09:10:00Z',
            ]),
        ];
        $this->installCoreFake();
    }

    /** @param PromiseInterface|Closure(Request): PromiseInterface $response */
    protected function core(string $route, PromiseInterface|Closure $response): void
    {
        $this->coreRoutes[$route] = $response;
    }

    protected function installCoreFake(): void
    {
        Http::fake(function (Request $request): PromiseInterface {
            $path = (string) parse_url($request->url(), PHP_URL_PATH);
            $key = $request->method().' '.mb_substr($path, mb_strlen('/internal/v1'));
            $port = parse_url($request->url(), PHP_URL_PORT);
            $response = $port === 21091 ? ($this->coreRoutes[$key] ?? null) : null;
            if ($response === null) {
                $response = $this->serviceResponse($request);
            }
            if ($response === null) {
                return Http::response(['error' => ['code' => 'not_found', 'message' => 'x']], 404);
            }

            return $response instanceof Closure ? $response($request) : $response;
        });
    }

    /** @param 'paste'|'comment'|'edit'|'collection'|'appeal'|'checkout'|'bio'|'banner' $form */
    protected function formToken(string $form = 'paste'): string
    {
        return MaskedTokens::mask($this->rawFormToken($form));
    }

    /** @param 'paste'|'comment'|'edit'|'collection'|'appeal'|'checkout'|'bio'|'banner' $form */
    protected function rawFormToken(string $form = 'paste'): string
    {
        return $this->app->make(FormTokens::class)->issue($form);
    }

    /** @return list<Request> */
    protected function coreRequests(string $route): array
    {
        [$method, $suffix] = explode(' ', $route, 2);
        $sent = [];
        foreach ($this->app->make(Factory::class)->recorded() as [$request]) {
            $path = (string) parse_url($request->url(), PHP_URL_PATH);
            if ($request->method() === $method && $path === '/internal/v1'.$suffix) {
                $sent[] = $request;
            }
        }

        return $sent;
    }

    protected static function header(Request $request, string $name): string
    {
        $value = $request->header($name)[0] ?? '';

        return is_string($value) ? $value : '';
    }

    /** @return array<string, mixed> */
    protected function coreBody(Request $request): array
    {
        $decoded = json_decode($request->body(), true, 64, JSON_THROW_ON_ERROR);
        $this->assertIsArray($decoded);
        $out = [];
        foreach ($decoded as $key => $value) {
            $out[(string) $key] = $value;
        }

        return $out;
    }

    /**
     * @param  array<string, mixed>  $overrides
     * @return array<string, mixed>
     */
    protected static function paste(array $overrides = []): array
    {
        return array_merge([
            'id' => 'Ab3dE5gH9jK1',
            'title' => 'hello world',
            'owner_id' => '0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b',
            'owner_name' => 'alice_01',
            'syntax' => 'python',
            'visibility' => 'public',
            'status' => 'active',
            'tombstone_reason' => null,
            'encrypted' => false,
            'burn_after_read' => false,
            'has_password' => false,
            'comments_enabled' => true,
            'size_bytes' => 9,
            'line_count' => 1,
            'views' => 7,
            'comment_count' => 0,
            'pinned' => false,
            'created_at' => '2026-10-31T09:00:00Z',
            'expires_at' => null,
            'status_changed_at' => null,
            'revision' => 1,
            'updated_at' => null,
            'revision_changes' => ['created'],
            'revision_message' => '',
            'syntax_detected' => false,
            'forked_from' => null,
            'max_views' => null,
            'views_left' => null,
            'consumed' => false,
            'e2e' => null,
        ], $overrides);
    }

    /**
     * @param  array<string, mixed>  $overrides
     * @return array<string, mixed>
     */
    protected static function revision(array $overrides = []): array
    {
        return array_merge([
            'paste_id' => 'Ab3dE5gH9jK1',
            'revision' => 1,
            'current' => false,
            'title' => 'hello world',
            'syntax' => 'python',
            'syntax_detected' => false,
            'visibility' => 'public',
            'expires_at' => null,
            'size_bytes' => 9,
            'line_count' => 1,
            'changes' => ['created'],
            'message' => '',
            'created_at' => '2026-10-31T09:00:00Z',
            'superseded_at' => '2026-10-31T10:00:00Z',
            'removed' => null,
            'e2e' => null,
        ], $overrides);
    }

    /**
     * @param  array<string, mixed>  $overrides
     * @return array<string, mixed>
     */
    protected static function collection(array $overrides = []): array
    {
        return array_merge([
            'id' => 'Co11ection01',
            'owner_id' => '0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b',
            'owner_name' => 'alice_01',
            'title' => 'my <notes>',
            'description' => "line one\nline two",
            'visibility' => 'public',
            'status' => 'active',
            'items' => 1,
            'created_at' => '2026-10-31T09:00:00Z',
            'updated_at' => '2026-10-31T09:30:00Z',
            'status_changed_at' => null,
        ], $overrides);
    }

    /**
     * @param  array<string, mixed>  $overrides
     * @return array<string, mixed>
     */
    protected static function appeal(array $overrides = []): array
    {
        return array_merge([
            'id' => '0199a2b4-0000-7000-8000-0000000a0001',
            'paste_id' => 'Ab3dE5gH9jK1',
            'owner_name' => 'alice_01',
            'against' => 'hidden',
            'reason' => 'this was a mistake, please look again',
            'status' => 'open',
            'created_at' => '2026-10-31T09:00:00Z',
            'decided_at' => null,
            'decision_note' => '',
        ], $overrides);
    }

    /**
     * @param  array<string, mixed>  $overrides
     * @return array<string, mixed>
     */
    protected static function comment(array $overrides = []): array
    {
        return array_merge([
            'id' => '0199a2b4-0000-7000-8000-00000000c001',
            'paste_id' => 'Ab3dE5gH9jK1',
            'author_id' => '0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b',
            'author_name' => 'alice_01',
            'body' => 'hi',
            'status' => 'visible',
            'created_at' => '2026-10-31T09:00:00Z',
        ], $overrides);
    }

    /**
     * @param  array<string, bool>  $overrides
     * @return array<string, bool>
     */
    protected static function viewer(array $overrides = []): array
    {
        return array_merge([
            'is_owner' => false,
            'is_staff' => false,
            'can_delete' => false,
            'can_comment' => false,
            'can_report' => true,
        ], $overrides);
    }

    /**
     * @param  list<list<array{0: string, 1: string}>>  $lines
     * @return array<string, mixed>
     */
    protected static function highlighted(array $lines): array
    {
        $text = implode("\n", array_map(static fn (array $line): string => implode('', array_column($line, 1)), $lines));

        return self::documentContent(self::codeDocument($text, 'python', $lines));
    }

    /** @param array<string, mixed> $extra */
    protected static function coreError(int $status, string $code, array $extra = []): PromiseInterface
    {
        return Http::response(['error' => array_merge(['code' => $code, 'message' => 'x'], $extra)], $status);
    }

    protected static function user(string $role = 'user', string $username = 'alice_01'): User
    {
        $user = new User;
        $user->forceFill([
            'id' => '0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b',
            'username' => $username,
            'role' => $role,
            'locale' => 'en',
            'banned_at' => null,
            'created_at' => '2026-10-01 09:00:00+00',
            'auth_scheme' => 2,
            'theme' => 'classic',
            'shortcuts' => true,
        ]);
        $user->exists = true;

        return $user;
    }
}
