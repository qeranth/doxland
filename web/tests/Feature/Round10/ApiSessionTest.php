<?php

declare(strict_types=1);

namespace Tests\Feature\Round10;

use App\Api\RateClasses;
use App\Api\Respond;
use App\Auth\Authenticator;
use App\Support\Http\Secrets;
use Carbon\CarbonImmutable;
use GuzzleHttp\Promise\PromiseInterface;
use Illuminate\Foundation\Testing\RefreshDatabase;
use Illuminate\Http\Client\Request;
use Illuminate\Support\Facades\Http;
use Illuminate\Testing\TestResponse;
use Symfony\Component\HttpFoundation\Response;
use Tests\Feature\Account\Concerns\UsesAccounts;
use Tests\TestCase;

final class ApiSessionTest extends TestCase
{
    use RefreshDatabase;
    use UsesAccounts;

    private const ORIGIN = 'http://127.0.0.1';

    /**
     * @param  array<string, mixed>|null  $body
     * @param  array<string, string>  $headers
     * @return TestResponse<Response>
     */
    private function api(string $method, string $path, ?array $body = null, ?string $token = null, array $headers = []): TestResponse
    {
        $server = ['HTTP_ACCEPT' => 'application/json'];
        if ($method !== 'GET') {
            $server['HTTP_ORIGIN'] = self::ORIGIN;
            $server['HTTP_SEC_FETCH_SITE'] = 'same-origin';
        }
        if ($token !== null) {
            $server['HTTP_X_CSRF_TOKEN'] = $token;
        }
        if ($body !== null) {
            $server['CONTENT_TYPE'] = 'application/json';
        }
        foreach ($headers as $name => $value) {
            $server['HTTP_'.mb_strtoupper(str_replace('-', '_', $name))] = $value;
        }

        return $this->call($method, '/api/v1'.$path, [], $this->prepareCookiesForRequest(), [], $server, $body === null ? null : json_encode((object) $body, JSON_THROW_ON_ERROR));
    }

    /** @param TestResponse<Response> $response */
    private function text(TestResponse $response, string $path): string
    {
        $value = $response->json($path);
        $this->assertIsString($value);

        return $value;
    }

    /**
     * @param  TestResponse<Response>  $response
     * @return list<array<string, mixed>>
     */
    private function items(TestResponse $response): array
    {
        $items = $response->json('items');
        $this->assertIsArray($items);
        $out = [];
        foreach ($items as $item) {
            $this->assertIsArray($item);
            $row = [];
            foreach ($item as $key => $value) {
                $row[(string) $key] = $value;
            }
            $out[] = $row;
        }

        return $out;
    }

    private function guestToken(): string
    {
        $token = $this->api('GET', '/session')->assertOk()->json('csrf_token');
        $this->assertIsString($token);

        return $token;
    }

    /** @param TestResponse<Response> $response */
    private function assertEnvelope(TestResponse $response, int $status, string $code): void
    {
        $response->assertStatus($status)->assertJsonPath('error.code', $code)->assertHeader('Content-Type', 'application/json');
        $this->assertSame($response->headers->get('X-Request-Id'), $response->json('error.request_id'));
        $this->assertIsString($response->json('error.message'));
        $vary = array_map(trim(...), explode(',', implode(',', array_filter($response->baseResponse->getVary(), is_string(...)))));
        $this->assertSame([], array_diff(['Accept-Encoding', 'Authorization', 'Cookie'], $vary));
        $this->assertFalse($response->headers->has('Access-Control-Allow-Origin'));
    }

    public function test_a_guest_reads_the_session_without_starting_one_and_the_answer_is_secret(): void
    {
        $counted = $this->metric('doxland_api_requests_total', ['owner' => 'web', 'operation' => 'get_session', 'principal' => 'anon', 'status_class' => '2xx']);
        $response = $this->api('GET', '/session')->assertOk()
            ->assertJsonPath('account', null)->assertJsonPath('two_factor', null)->assertJsonPath('reauth_until', null)
            ->assertJsonPath('messages_ready', false)->assertJsonPath('locale', 'en')->assertJsonPath('theme', 'classic')
            ->assertHeader('Cache-Control', Respond::SECRET)->assertHeader(Secrets::HEADER, 'no');
        $this->assertMatchesRegularExpression('/\A[A-Za-z0-9_-]{16,256}\z/', $this->text($response, 'csrf_token'));
        $this->assertSame([], $response->headers->getCookies());
        $this->assertMatchesRegularExpression('/\A"web_read";r=\d+;t=\d+\z/', (string) $response->headers->get('RateLimit'));
        $this->assertSame('"web_read";q='.RateClasses::CLASSES['web_read'][0].';w=60', $response->headers->get('RateLimit-Policy'));
        $this->assertSame($counted + 1, $this->metric('doxland_api_requests_total', ['owner' => 'web', 'operation' => 'get_session', 'principal' => 'anon', 'status_class' => '2xx']));
    }

    public function test_the_boundary_refuses_credentials_methods_bodies_and_queries_with_the_envelope(): void
    {
        $this->assertEnvelope($this->api('GET', '/session', null, null, ['Authorization' => 'Bearer doxland_abc']), 400, 'credentials_conflict');
        $this->assertEnvelope($this->api('PATCH', '/session', ['a' => 1], $this->guestToken()), 405, 'method_not_allowed');
        $this->assertEnvelope($this->api('GET', '/no/such/operation'), 404, 'not_found');
        $this->assertEnvelope($this->call('GET', '/api/v1/session?a=1&a=2'), 400, 'bad_request');
        $this->assertEnvelope($this->call('GET', '/api/v1/session?Bad=1'), 400, 'bad_request');
        $this->assertEnvelope($this->call('GET', '/api/v1/session', [], [], [], ['CONTENT_TYPE' => 'application/json'], '{"a":1}'), 400, 'bad_request');
        config(['doxland.api_session' => 'off']);
        $this->assertEnvelope($this->api('GET', '/session'), 404, 'not_found');
    }

    public function test_unsafe_calls_need_the_token_the_origin_and_a_json_body_before_anything_runs(): void
    {
        $user = $this->makeUser();
        $token = $this->guestToken();
        $body = ['username' => $user->username, 'password_proof' => self::proof()];
        $this->assertEnvelope($this->api('POST', '/session', $body), 403, 'csrf_invalid');
        $this->assertEnvelope($this->api('POST', '/session', $body, 'x'.mb_substr($token, 1)), 403, 'csrf_invalid');
        $this->assertEnvelope($this->api('POST', '/session', $body, $token, ['Sec-Fetch-Site' => 'cross-site']), 403, 'csrf_invalid');
        $this->assertEnvelope($this->api('POST', '/session', $body, $token, ['Origin' => 'https://evil.example']), 403, 'csrf_invalid');
        $this->assertEnvelope($this->call('POST', '/api/v1/session', [], [], [], ['HTTP_ORIGIN' => self::ORIGIN, 'HTTP_X_CSRF_TOKEN' => $token, 'CONTENT_TYPE' => 'application/x-www-form-urlencoded'], 'username=a'), 403, 'csrf_invalid');
        $this->assertEnvelope($this->call('POST', '/api/v1/session', [], [], [], ['HTTP_X_CSRF_TOKEN' => $token, 'CONTENT_TYPE' => 'application/json'], '{}'), 403, 'csrf_invalid');
        $this->assertGuest();
        $this->assertSame(0, (int) $this->dbValue('SELECT count(*) FROM login_attempts'));
    }

    public function test_sign_in_strict_bodies_reauth_and_sign_out_through_the_api(): void
    {
        $user = $this->makeUser();
        $token = $this->guestToken();
        $this->assertEnvelope($this->api('POST', '/session', ['username' => $user->username, 'password_proof' => self::proof(), 'remember' => true], $token), 422, 'validation_failed');
        $this->assertEnvelope($this->call('POST', '/api/v1/session', [], [], [], ['HTTP_ORIGIN' => self::ORIGIN, 'HTTP_SEC_FETCH_SITE' => 'same-origin', 'HTTP_X_CSRF_TOKEN' => $token, 'CONTENT_TYPE' => 'application/json'], '{"username":"a","username":"b"}'), 400, 'bad_request');
        $wrong = $this->api('POST', '/session', ['username' => $user->username, 'password_proof' => self::proof('another-password-99')], $token);
        $this->assertEnvelope($wrong, 422, 'validation_failed');
        $wrong->assertJsonPath('error.fields.credentials.0', 'invalid');
        $signed = $this->api('POST', '/session', ['username' => $user->username, 'password_proof' => self::proof()], $token)->assertOk()
            ->assertJsonPath('account.username', $user->username)->assertJsonPath('account.role', 'user')->assertHeader('Cache-Control', Respond::SECRET);
        $this->assertAuthenticatedAs($user);
        $sessionToken = $this->text($signed, 'csrf_token');
        $this->api('GET', '/session')->assertOk()->assertJsonPath('account.id', $user->id)->assertJsonPath('two_factor.enabled', false);
        $this->assertEnvelope($this->api('POST', '/session', ['username' => $user->username, 'password_proof' => self::proof()], $sessionToken), 403, 'forbidden');
        $this->assertEnvelope($this->api('POST', '/session/reauth', ['password_proof' => self::proof('another-password-99')], $sessionToken), 422, 'validation_failed');
        $reauth = $this->api('POST', '/session/reauth', ['password_proof' => self::proof()], $sessionToken)->assertOk();
        $this->assertMatchesRegularExpression('/\A\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}Z\z/', $this->text($reauth, 'reauth_until'));
        $this->api('DELETE', '/session', null, $this->text($reauth, 'csrf_token'))->assertNoContent();
        $this->assertGuest();
        $this->assertCount(1, $this->serviceRequests('core', 'POST /events/revoke'));
    }

    public function test_a_second_factor_completes_a_pending_sign_in(): void
    {
        $user = $this->makeUser();
        $secret = $this->enableTotp($user);
        $token = $this->guestToken();
        $step = $this->api('POST', '/session', ['username' => $user->username, 'password_proof' => self::proof()], $token)->assertStatus(202)
            ->assertJsonPath('next', 'two_factor')->assertJsonPath('methods', ['totp', 'recovery_code']);
        $this->assertGuest();
        $pending = $this->text($step, 'csrf_token');
        $this->assertEnvelope($this->api('POST', '/session/two-factor', ['code' => '000000'], $pending), 422, 'validation_failed');
        $this->api('POST', '/session/two-factor', ['code' => $this->totpCode($secret)], $pending)->assertOk()->assertJsonPath('account.username', $user->username);
        $this->assertAuthenticatedAs($user);
        $this->api('GET', '/session')->assertJsonPath('two_factor', ['enabled' => true, 'confirmed' => true]);
    }

    public function test_sign_in_attempts_are_limited_with_headers(): void
    {
        $token = $this->guestToken();
        [$quota] = RateClasses::CLASSES['sign_in'];
        for ($i = 0; $i < $quota; $i++) {
            $this->api('POST', '/session', ['username' => 'nobody_'.$i, 'password_proof' => self::proof()], $token)->assertStatus(422);
        }
        $limited = $this->api('POST', '/session', ['username' => 'nobody_x', 'password_proof' => self::proof()], $token);
        $this->assertEnvelope($limited, 429, 'rate_limited');
        $this->assertSame('"sign_in";q='.$quota.';w=300', $limited->headers->get('RateLimit-Policy'));
        $this->assertMatchesRegularExpression('/\A"sign_in";r=0;t=\d+\z/', (string) $limited->headers->get('RateLimit'));
        $retry = $limited->json('error.retry_after');
        $this->assertIsInt($retry);
        $this->assertSame((string) $retry, $limited->headers->get('Retry-After'));
    }

    public function test_member_operations_refuse_guests_and_list_and_end_sessions(): void
    {
        $this->assertEnvelope($this->api('GET', '/me/sessions'), 401, 'unauthorized');
        $this->assertEnvelope($this->api('GET', '/me/security'), 401, 'unauthorized');
        $user = $this->makeUser();
        $other = $this->registerSession($user)['id'];
        $current = $this->signIn($user);
        $token = $this->text($this->api('GET', '/session'), 'csrf_token');
        $items = $this->items($this->api('GET', '/me/sessions')->assertOk());
        $this->assertCount(2, $items);
        $this->assertSame([$current], array_values(array_map(static fn (array $s): mixed => $s['id'], array_filter($items, static fn (array $s): bool => $s['current'] === true))));
        $this->api('GET', '/me/security')->assertOk()->assertJsonPath('security.two_factor', 'off')->assertJsonPath('security.sessions', 2)
            ->assertHeader('Cache-Control', Respond::NO_STORE);
        $this->assertEnvelope($this->api('DELETE', '/me/sessions/0199a2b4-0000-7000-8000-000000000000', null, $token), 404, 'not_found');
        $this->assertEnvelope($this->api('DELETE', '/me/sessions/not-a-uuid', null, $token), 404, 'not_found');
        $this->api('POST', '/me/sessions/revoke-others', null, $token)->assertOk()->assertJsonPath('revoked', 1);
        $this->assertSame('revoked', $this->sessionState($other));
        $this->assertSame('active', $this->sessionState($current));
        $revocations = $this->serviceRequests('core', 'POST /events/revoke');
        $this->assertCount(1, $revocations);
        $this->assertSame('service:sessions', $this->actorHeader($revocations[0]));
        $this->assertSame('-', $this->headerOf($revocations[0], 'X-Doxland-Client-Ip'));
        $wrap = $this->api('GET', '/me/keyring/wrap')->assertOk()->assertHeader('Cache-Control', Respond::SECRET);
        $this->assertMatchesRegularExpression('/\A[A-Za-z0-9_-]{87}\z/', $this->text($wrap, 'wrap'));
    }

    public function test_preferences_for_guests_use_cookies_and_for_members_the_account(): void
    {
        $token = $this->guestToken();
        $this->api('GET', '/me/preferences')->assertOk()->assertJsonPath('preferences.theme', 'classic')->assertJsonPath('preferences.shortcuts', true);
        $this->assertEnvelope($this->api('PUT', '/me/preferences', [], $token), 422, 'validation_failed');
        $this->assertEnvelope($this->api('PUT', '/me/preferences', ['locale' => 'xx'], $token), 422, 'validation_failed');
        $this->assertEnvelope($this->api('PUT', '/me/preferences', ['theme' => 'amber'], $token), 422, 'validation_failed');
        $guest = $this->api('PUT', '/me/preferences', ['theme' => 'green', 'shortcuts' => false, 'code_wrap' => true], $token)->assertOk()
            ->assertJsonPath('preferences.theme', 'green')->assertJsonPath('preferences.shortcuts', false)->assertJsonPath('preferences.code_wrap', true);
        $names = array_map(static fn ($cookie): string => $cookie->getName(), $guest->headers->getCookies());
        sort($names);
        $this->assertSame(['doxland_code', 'doxland_keys', 'doxland_theme'], $names);
        $user = $this->makeUser();
        $this->signIn($user);
        $member = $this->text($this->api('GET', '/session'), 'csrf_token');
        $this->api('PUT', '/me/preferences', ['locale' => 'tr', 'shortcuts' => false], $member)->assertOk()->assertJsonPath('preferences.locale', 'tr');
        $this->assertSame('tr', $this->dbValue('SELECT locale FROM users WHERE id = ?', [$user->id]));
        $this->assertFalse($this->dbValue('SELECT shortcuts FROM users WHERE id = ?', [$user->id]));
    }

    public function test_every_operation_answers_its_documented_refusals(): void
    {
        $this->assertEnvelope($this->api('GET', '/config', null, null, ['Authorization' => 'Bearer x']), 400, 'credentials_conflict');
        $this->assertEnvelope($this->api('GET', '/me/preferences', null, null, ['Authorization' => 'Bearer x']), 400, 'credentials_conflict');
        $this->assertEnvelope($this->api('GET', '/me/keyring/wrap'), 401, 'unauthorized');
        $this->assertEnvelope($this->api('DELETE', '/session'), 403, 'csrf_invalid');
        $this->assertEnvelope($this->api('POST', '/me/sessions/revoke-others'), 403, 'csrf_invalid');
        $this->assertEnvelope($this->api('POST', '/me/sessions/revoke-all'), 403, 'csrf_invalid');
        $this->assertEnvelope($this->api('POST', '/session/two-factor', ['code' => '123456'], $this->guestToken()), 403, 'forbidden');
        $user = $this->makeUser();
        $other = $this->registerSession($user)['id'];
        $this->signIn($user);
        $token = $this->text($this->api('GET', '/session'), 'csrf_token');
        $this->api('DELETE', '/me/sessions/'.$other, null, $token)->assertNoContent();
        $this->assertSame('revoked', $this->sessionState($other));
        $this->api('POST', '/me/sessions/revoke-all', null, $token)->assertNoContent();
        $this->assertGuest();
    }

    public function test_a_password_change_needs_the_step_up_and_both_proofs_and_ends_other_sessions(): void
    {
        $user = $this->makeUser();
        $other = $this->registerSession($user)['id'];
        $current = $this->signIn($user, true, false);
        $token = $this->text($this->api('GET', '/session'), 'csrf_token');
        $fresh = 'another-password-99';
        $body = ['current_password_proof' => self::proof(), 'new_password_proof' => self::proof($fresh), 'vault_wrap' => self::vaultWrap($fresh)];
        $this->assertEnvelope($this->api('PUT', '/me/password', $body, $token), 403, 'step_up_required');
        $this->session([Authenticator::REAUTH_AT => CarbonImmutable::now()->getTimestamp()]);
        $this->assertEnvelope($this->api('PUT', '/me/password', ['vault_wrap' => 'x'] + $body, $token), 422, 'validation_failed');
        $this->assertEnvelope($this->api('PUT', '/me/password', ['current_password_proof' => self::proof($fresh)] + $body, $token), 422, 'validation_failed');
        $this->assertEnvelope($this->api('PUT', '/me/password', ['new_password_proof' => self::proof()] + $body, $token), 422, 'validation_failed');
        $this->assertSame(1, $user->refresh()->vault_v);
        $this->api('PUT', '/me/password', $body, $token)->assertNoContent();
        $this->assertSame(2, $user->refresh()->vault_v);
        $this->assertSame('revoked', $this->sessionState($other));
        $this->assertSame('active', $this->sessionState($current));
        $this->assertCount(1, $this->serviceRequests('core', 'POST /events/revoke'));
    }

    public function test_config_is_public_with_a_validator(): void
    {
        $first = $this->api('GET', '/config')->assertOk()->assertHeader('Cache-Control', Respond::PRIVATE_MINUTE)
            ->assertJsonPath('default_locale', 'en')->assertJsonPath('switches.messages', true)->assertJsonPath('limits.photos_per_message', 4);
        $tag = (string) $first->headers->get('ETag');
        $this->assertMatchesRegularExpression('/\A"[A-Za-z0-9_-]{22}"\z/', $tag);
        $locales = $first->json('locales');
        $this->assertIsArray($locales);
        $this->assertCount(27, $locales);
        $this->api('GET', '/config', null, null, ['If-None-Match' => $tag])->assertStatus(304)->assertHeader('ETag', $tag);
    }

    public function test_event_tokens_check_topics_before_core_and_pass_the_session_tag(): void
    {
        Http::fake([self::CORE.'/events/tokens' => static function (Request $request): PromiseInterface {
            $body = json_decode($request->body(), true);

            return Http::response(['token' => 'dxe_'.str_repeat('a', 43), 'expires_at' => '2099-01-01T00:00:00Z', 'topics' => is_array($body) ? $body['topics'] : []], 201);
        }]);
        $token = $this->guestToken();
        $this->assertEnvelope($this->api('POST', '/events/tokens', ['topics' => ['me']], $token), 403, 'topic_forbidden');
        $this->assertEnvelope($this->api('POST', '/events/tokens', ['topics' => []], $token), 422, 'validation_failed');
        $this->assertEnvelope($this->api('POST', '/events/tokens', ['topics' => ['live', 'live']], $token), 422, 'validation_failed');
        $this->assertEnvelope($this->api('POST', '/events/tokens', ['topics' => ['paste:short']], $token), 422, 'validation_failed');
        $this->assertSame([], $this->serviceRequests('core', 'POST /events/tokens'));
        $this->api('POST', '/events/tokens', ['topics' => ['live']], $token)->assertOk()->assertJsonPath('topics', ['live'])
            ->assertHeader('Cache-Control', Respond::SECRET);
        $sent = $this->serviceRequests('core', 'POST /events/tokens');
        $this->assertCount(1, $sent);
        $this->assertSame(['topics' => ['live'], 'session_tag' => null], json_decode($sent[0]->body(), true));
        $user = $this->makeUser();
        $this->signIn($user);
        $member = $this->text($this->api('GET', '/session'), 'csrf_token');
        $this->api('POST', '/events/tokens', ['topics' => ['me']], $member)->assertOk();
        $tagged = json_decode($this->serviceRequests('core', 'POST /events/tokens')[1]->body(), true);
        $this->assertIsArray($tagged);
        $this->assertIsString($tagged['session_tag']);
        $this->assertMatchesRegularExpression('/\A[A-Za-z0-9_-]{43}\z/', $tagged['session_tag']);
        config(['doxland.events' => 'off']);
        $this->assertEnvelope($this->api('POST', '/events/tokens', ['topics' => ['live']], $member), 404, 'not_found');
    }

    public function test_the_staff_event_topic_needs_a_staff_session_with_a_confirmed_second_factor(): void
    {
        Http::fake([self::CORE.'/events/tokens' => Http::response(['token' => 'dxe_'.str_repeat('a', 43), 'expires_at' => '2099-01-01T00:00:00Z', 'topics' => ['staff']], 201)]);
        $this->signIn($this->makeUser(), false);
        $member = $this->text($this->api('GET', '/session'), 'csrf_token');
        $this->assertEnvelope($this->api('POST', '/events/tokens', ['topics' => ['staff']], $member), 403, 'topic_forbidden');
        $this->signIn($this->staff(), false);
        $token = $this->text($this->api('GET', '/session'), 'csrf_token');
        $this->assertEnvelope($this->api('POST', '/events/tokens', ['topics' => ['live', 'staff']], $token), 403, 'topic_forbidden');
        $this->assertSame([], $this->serviceRequests('core', 'POST /events/tokens'));
        $this->session([Authenticator::SECOND_FACTOR_AT => CarbonImmutable::now()->getTimestamp()]);
        $this->api('POST', '/events/tokens', ['topics' => ['staff']], $token)->assertOk()->assertJsonPath('topics', ['staff']);
        $this->assertCount(1, $this->serviceRequests('core', 'POST /events/tokens'));
    }

    public function test_session_revocations_need_a_fresh_reauthentication_like_their_pages(): void
    {
        $user = $this->makeUser();
        $other = $this->registerSession($user)['id'];
        $this->signIn($user, true, false);
        $token = $this->text($this->api('GET', '/session'), 'csrf_token');
        foreach ([['DELETE', '/me/sessions/'.$other], ['POST', '/me/sessions/revoke-others'], ['POST', '/me/sessions/revoke-all']] as [$method, $path]) {
            $refused = $this->api($method, $path, null, $token);
            $this->assertEnvelope($refused, 403, 'step_up_required');
            $refused->assertJsonPath('error.reason', 'reauth');
        }
        $this->assertSame('active', $this->sessionState($other));
        $this->session([Authenticator::REAUTH_AT => CarbonImmutable::now()->getTimestamp()]);
        $this->api('POST', '/me/sessions/revoke-others', null, $token)->assertOk()->assertJsonPath('revoked', 1);
        $this->assertSame('revoked', $this->sessionState($other));
    }
}
