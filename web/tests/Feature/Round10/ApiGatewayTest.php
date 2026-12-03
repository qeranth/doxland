<?php

declare(strict_types=1);

namespace Tests\Feature\Round10;

use App\Api\Operations;
use App\Api\OperationTable;
use App\Auth\Authenticator;
use App\Auth\SessionRegistry;
use Carbon\CarbonImmutable;
use Illuminate\Foundation\Testing\RefreshDatabase;
use Illuminate\Http\Client\Request;
use Illuminate\Support\Facades\Http;
use Illuminate\Testing\TestResponse;
use Symfony\Component\HttpFoundation\Response;
use Tests\Feature\Account\Concerns\UsesAccounts;
use Tests\TestCase;

final class ApiGatewayTest extends TestCase
{
    use RefreshDatabase;
    use UsesAccounts;

    private const ID = 'Ab3dE5gH9jK1';

    /**
     * @param  array<string, string>  $params
     * @param  list<string>  $auth
     * @return array<string, mixed>
     */
    private static function row(string $method, string $path, string $regex, array $params, array $auth, string $stepUp = 'none', ?string $role = null, bool $body = false, bool $secret = false): array
    {
        return [
            'method' => $method, 'path' => $path, 'regex' => $regex, 'params' => $params, 'owner' => 'core', 'auth' => $auth, 'role' => $role,
            'step_up' => $stepUp, 'rate_class' => 'read', 'idempotent' => $body, 'cache' => 'none', 'secret' => $secret, 'events' => [],
            'deprecated' => false, 'sunset' => null, 'since' => '1.1.0', 'body' => $body, 'body_max' => $body ? 1024 : null,
        ];
    }

    protected function setUp(): void
    {
        parent::setUp();
        $this->app->instance(OperationTable::class, new OperationTable(array_merge(Operations::ALL, [
            'getMeCounts' => self::row('GET', '/api/v1/me/counts', '#^/api/v1/me/counts$#D', [], ['session']),
            'getPaste' => self::row('GET', '/api/v1/pastes/{id}', '#^/api/v1/pastes/(?<id>[0-9A-Za-z]{12})$#D', ['id' => '^[0-9A-Za-z]{12}$'], ['anon', 'key', 'session']),
            'createCrew' => self::row('POST', '/api/v1/crews', '#^/api/v1/crews$#D', [], ['session'], 'none', null, true),
            'transferCrew' => self::row('POST', '/api/v1/crews/{tag}/transfer', '#^/api/v1/crews/(?<tag>[a-z][a-z0-9]{1,4})/transfer$#D', ['tag' => '^[a-z][a-z0-9]{1,4}$'], ['session'], 'reauth', null, true),
            'staffQueue' => self::row('GET', '/api/v1/staff/queue', '#^/api/v1/staff/queue$#D', [], ['session'], 'none', 'moderator'),
            'getDmIdentity' => self::row('GET', '/api/v1/dm/identity', '#^/api/v1/dm/identity$#D', [], ['session'], 'none', null, false, true),
        ])));
        Http::fake([
            self::CORE.'/api/pastes/*' => Http::response('{"paste":{"id":"'.self::ID.'"}}', 200, ['Content-Type' => 'application/json']),
            self::CORE.'/api/crews' => Http::response('{"crew":{"tag":"abc"}}', 201, ['Content-Type' => 'application/json', 'Location' => '/api/v1/crews/abc', 'Idempotency-Replayed' => 'true']),
            self::CORE.'/api/crews/abc/transfer' => Http::response('{"crew":{"tag":"abc"}}', 200, ['Content-Type' => 'application/json']),
            self::CORE.'/api/staff/queue' => Http::response('{"items":[]}', 200, ['Content-Type' => 'application/json']),
        ]);
    }

    /**
     * @param  array<string, string>  $headers
     * @return TestResponse<Response>
     */
    private function api(string $method, string $uri, ?string $body = null, array $headers = []): TestResponse
    {
        $server = ['HTTP_ACCEPT' => 'application/json'];
        if ($method !== 'GET') {
            $server['HTTP_ORIGIN'] = 'http://127.0.0.1';
            $server['HTTP_SEC_FETCH_SITE'] = 'same-origin';
            $token = $this->get('/api/v1/session')->json('csrf_token');
            $server['HTTP_X_CSRF_TOKEN'] = is_string($token) ? $token : '';
        }
        if ($body !== null) {
            $server['CONTENT_TYPE'] = 'application/json';
        }
        foreach ($headers as $name => $value) {
            $server['HTTP_'.mb_strtoupper(str_replace('-', '_', $name))] = $value;
        }

        return $this->call($method, $uri, [], $this->prepareCookiesForRequest(), [], $server, $body);
    }

    /** @return list<Request> */
    private function forwarded(string $route): array
    {
        return $this->serviceRequests('core', $route);
    }

    public function test_a_member_read_is_forwarded_signed_with_the_session_actor_and_core_headers_pass_unchanged(): void
    {
        Http::fake([self::CORE.'/api/me/counts' => Http::response('{"notifications":2,"messages":1}', 200, ['Content-Type' => 'application/json', 'ETag' => '"AAAAAAAAAAAAAAAAAAAAAA"', 'Cache-Control' => 'no-cache, private', 'RateLimit-Policy' => '"read";q=600;w=60', 'RateLimit' => '"read";r=599;t=60', 'X-Secret-Core' => 'never'])]);
        $user = $this->makeUser();
        $this->signIn($user);
        $before = $this->metric('doxland_web_gateway_total', ['outcome' => 'forwarded']);
        $response = $this->api('GET', '/api/v1/me/counts', null, ['If-None-Match' => '"BBBBBBBBBBBBBBBBBBBBBB"'])->assertOk();
        $this->assertSame('{"notifications":2,"messages":1}', $response->getContent());
        $response->assertHeader('ETag', '"AAAAAAAAAAAAAAAAAAAAAA"')->assertHeader('RateLimit', '"read";r=599;t=60')->assertHeader('Content-Type', 'application/json');
        $this->assertFalse($response->headers->has('X-Secret-Core'));
        $sent = $this->forwarded('GET /api/me/counts');
        $this->assertCount(1, $sent);
        $this->assertSame('user:'.$user->id.':user', $this->actorHeader($sent[0]));
        $this->assertSame('"BBBBBBBBBBBBBBBBBBBBBB"', $this->headerOf($sent[0], 'If-None-Match'));
        $this->assertSame('', $this->headerOf($sent[0], 'Cookie'));
        $this->assertSame($before + 1, $this->metric('doxland_web_gateway_total', ['outcome' => 'forwarded']));
    }

    public function test_answers_of_secret_operations_are_never_stored_tagged_or_compressed(): void
    {
        Http::fake([self::CORE.'/api/dm/identity' => Http::response('{"identity":"c2VjcmV0"}', 200, ['Content-Type' => 'application/json', 'Cache-Control' => 'no-store, private, no-transform', 'ETag' => '"AAAAAAAAAAAAAAAAAAAAAA"'])]);
        $this->signIn($this->makeUser());
        $secret = $this->api('GET', '/api/v1/dm/identity')->assertOk();
        $secret->assertHeader('X-Doxland-Compress', 'no')->assertHeader('Cache-Control', 'no-store, no-transform, private');
        $this->assertFalse($secret->headers->has('ETag'));
        $plain = $this->api('GET', '/api/v1/pastes/'.self::ID)->assertOk();
        $this->assertFalse($plain->headers->has('X-Doxland-Compress'));
    }

    public function test_paths_are_rebuilt_from_the_template_and_anything_else_never_reaches_core(): void
    {
        $this->api('GET', '/api/v1/pastes/'.self::ID)->assertOk();
        $this->assertSame('anon', $this->actorHeader($this->forwarded('GET /api/pastes/'.self::ID)[0]));
        foreach (['/api/v1/pastes/short', '/api/v1/pastes/Ab3dE5gH9jK1/extra', '/api/v1/pastes/Ab3dE%2FgH9jK1', '/api/v1/pastes/..%2Fme%2Fcounts', '/api/v1/internal/v1/pastes', '/api/v1/pastes/Ab3dE5gH9jK%31'] as $uri) {
            $this->assertContains($this->api('GET', $uri)->status(), [400, 404], $uri);
        }
        $this->assertCount(1, $this->forwarded('GET /api/pastes/'.self::ID));
        $this->api('GET', '/api/v1/pastes/'.self::ID.'?Bad=1')->assertStatus(400)->assertJsonPath('error.code', 'bad_request');
        $this->api('GET', '/api/v1/pastes/'.self::ID.'?q=a+b&after=x%2Fy')->assertOk();
        $last = $this->forwarded('GET /api/pastes/'.self::ID);
        $this->assertSame('q=a%20b&after=x%2Fy', (string) parse_url($last[count($last) - 1]->url(), PHP_URL_QUERY));
        $this->api('DELETE', '/api/v1/me/counts')->assertStatus(405)->assertHeader('Allow', 'GET')->assertJsonPath('error.code', 'method_not_allowed');
    }

    public function test_session_operations_refuse_guests_and_creates_pass_the_body_and_the_idempotency_key(): void
    {
        $this->api('GET', '/api/v1/me/counts')->assertStatus(401)->assertJsonPath('error.code', 'unauthorized');
        $this->assertSame([], $this->forwarded('GET /api/me/counts'));
        $this->signIn($this->makeUser());
        $body = '{"tag":"abc","name":"a crew"}';
        $this->api('POST', '/api/v1/crews', $body, ['Idempotency-Key' => 'k-0123456789abcdef'])->assertStatus(201)
            ->assertHeader('Location', '/api/v1/crews/abc')->assertHeader('Idempotency-Replayed', 'true');
        $sent = $this->forwarded('POST /api/crews');
        $this->assertSame($body, $sent[0]->body());
        $this->assertSame('k-0123456789abcdef', $this->headerOf($sent[0], 'Idempotency-Key'));
        $this->api('POST', '/api/v1/crews', str_repeat(' ', 1025).'{}')->assertStatus(413);
        $this->api('POST', '/api/v1/crews', '{}', ['Idempotency-Key' => "bad\x01key"])->assertStatus(400);
        $this->assertCount(1, $this->forwarded('POST /api/crews'));
    }

    public function test_step_up_and_staff_roles_are_checked_before_forwarding(): void
    {
        $user = $this->makeUser();
        $this->signIn($user, false, false);
        $this->api('POST', '/api/v1/crews/abc/transfer', '{"to":"bob_01"}')->assertStatus(403)
            ->assertJsonPath('error.code', 'step_up_required')->assertJsonPath('error.reason', 'reauth');
        $this->assertSame([], $this->forwarded('POST /api/crews/abc/transfer'));
        $this->session([Authenticator::REAUTH_AT => CarbonImmutable::now()->getTimestamp()]);
        $this->api('POST', '/api/v1/crews/abc/transfer', '{"to":"bob_01"}')->assertOk();
        $this->api('GET', '/api/v1/staff/queue')->assertStatus(403)->assertJsonPath('error.code', 'forbidden');
        $staff = $this->staff();
        $session = $this->registerSession($staff);
        $this->withSession([SessionRegistry::KEY => $session['key']])->actingAs($staff);
        $this->api('GET', '/api/v1/staff/queue')->assertStatus(403)->assertJsonPath('error.reason', 'two_factor');
        $this->session([Authenticator::SECOND_FACTOR_AT => CarbonImmutable::now()->getTimestamp()]);
        $this->api('GET', '/api/v1/staff/queue')->assertOk();
        $this->assertSame('user:'.$staff->id.':moderator', $this->actorHeader($this->forwarded('GET /api/staff/queue')[0]));
    }

    public function test_core_failures_become_the_unavailable_envelope(): void
    {
        $this->signIn($this->makeUser());
        Http::fake([self::CORE.'/api/me/counts' => Http::response('{"error":{"code":"internal"}}', 503, ['Content-Type' => 'application/json', 'Retry-After' => '7'])]);
        $this->api('GET', '/api/v1/me/counts')->assertStatus(503)->assertJsonPath('error.code', 'service_unavailable');
    }
}
