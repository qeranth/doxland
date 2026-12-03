<?php

declare(strict_types=1);

namespace Tests\Feature\Round8;

use App\Auth\Middleware\EnsureSessionIsValid;
use App\Support\MaskedTokens;
use Illuminate\Foundation\Testing\RefreshDatabase;
use Illuminate\Http\Client\Request;
use Illuminate\Support\Facades\Http;
use Tests\Feature\Public\Concerns\FakesCore;
use Tests\TestCase;

final class WriteRoutesCsrfTest extends TestCase
{
    use FakesCore;
    use RefreshDatabase;

    private const GID = 'AbCdEfGhIjKlMnOpQrStUg';

    private const SESSION = ['_token' => 'csrf-token-value-0123456789abcdef0123'];

    private const NAV = ['X-Doxland-Nav' => '1', 'X-Doxland-Nav-Purpose' => 'navigate', 'Sec-Fetch-Dest' => 'empty'];

    /** @var array<string, array<string, string>> */
    private const FORMS = [
        '/friends/bob_02/request' => [],
        '/friends/bob_02/remove' => [],
        '/account/friends' => ['requests' => 'everyone', 'list' => 'me', 'group_adds' => '1'],
        '/groups/'.self::GID.'/mute' => [],
        '/groups/'.self::GID.'/report' => ['reason' => 'spam'],
        '/admin/groups/'.self::GID.'/close' => ['reason' => 'abuse controls', 'confirm' => '1'],
        '/admin/users/bob_02/groups/suspend' => ['reason' => 'abuse controls'],
    ];

    public function test_every_round_8_write_refuses_a_missing_wrong_or_cross_site_token_before_core(): void
    {
        $this->app->detectEnvironment(static fn (): string => 'qa');
        $this->withoutMiddleware(EnsureSessionIsValid::class);
        $this->actingAs(self::user('admin', 'root_admin'));
        $masked = MaskedTokens::mask(self::SESSION['_token']);
        foreach (self::FORMS as $path => $body) {
            $this->withSession(self::SESSION)->post($path, $body)->assertStatus(419);
            $this->withSession(self::SESSION)->post($path, $body + ['_token' => 'wrong'])->assertStatus(419);
            $this->withSession(self::SESSION)->withHeader('Sec-Fetch-Site', 'cross-site')->post($path, $body + ['_token' => $masked])->assertStatus(419);
            $this->flushHeaders();
            $fragment = $this->withSession(self::SESSION)->withHeaders(self::NAV + ['Origin' => 'https://other.example'])->post($path, $body + ['_token' => $masked]);
            $this->flushHeaders();
            if (str_starts_with($path, '/admin/')) {
                $fragment->assertStatus(419);
            } else {
                $fragment->assertOk()->assertHeader('Content-Type', 'application/vnd.doxland.nav+json; charset=utf-8');
                $envelope = json_decode((string) $fragment->getContent(), true, 8, JSON_THROW_ON_ERROR);
                $this->assertIsArray($envelope);
                $this->assertSame(419, $envelope['status'] ?? null, $path);
            }
        }
        foreach (['groups', 'friends/bob_02/identity', 'groups/'.self::GID.'/messages', 'bundles'] as $path) {
            $this->withSession(self::SESSION)->postJson('/j/dm/'.$path, [])->assertStatus(419);
            $this->withSession(self::SESSION)->withHeaders(['X-CSRF-TOKEN' => $masked, 'Sec-Fetch-Site' => 'cross-site'])->postJson('/j/dm/'.$path, [])->assertStatus(419);
            $this->flushHeaders();
        }
        $writes = Http::recorded(static fn (Request $request): bool => $request->method() !== 'GET');
        $this->assertSame([], $writes->all());
    }

    public function test_a_same_origin_form_with_its_masked_token_passes_the_check(): void
    {
        $this->app->detectEnvironment(static fn (): string => 'qa');
        $this->withoutMiddleware(EnsureSessionIsValid::class);
        $this->actingAs(self::user());
        $this->core('POST /friends/bob_02/request', Http::response(['state' => 'sent']));
        $masked = MaskedTokens::mask(self::SESSION['_token']);
        $answer = $this->withSession(self::SESSION)->withHeader('Sec-Fetch-Site', 'same-origin')->post('/friends/bob_02/request', ['_token' => $masked]);
        $this->assertNotSame(419, $answer->getStatusCode());
        $this->assertCount(1, $this->coreRequests('POST /friends/bob_02/request'));
    }
}
