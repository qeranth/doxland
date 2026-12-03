<?php

declare(strict_types=1);

namespace Tests\Feature\Security;

use App\Auth\Middleware\EnsureSessionIsValid;
use App\Core\Admin\Data\Job;
use App\Core\MisconfiguredService;
use App\Http\Middleware\PageCache;
use App\Http\Middleware\SecurityHeaders;
use App\Support\Integrity\IntegrityManifest;
use App\Support\Integrity\Subresources;
use App\Support\SiteUrl;
use Illuminate\Support\Facades\Http;
use Tests\Feature\Public\Concerns\FakesCore;
use Tests\TestCase;

final class Round3HardeningTest extends TestCase
{
    use FakesCore;

    private const ID = 'Ab3dE5gH9jK1';

    public function test_only_crypto_pages_may_start_workers_from_blobs_and_compile_wasm(): void
    {
        $plain = SecurityHeaders::htmlPolicy('n', false);
        $crypto = SecurityHeaders::htmlPolicy('n', false, true);
        $this->assertStringNotContainsString('blob:', $plain);
        $this->assertStringNotContainsString('wasm-unsafe-eval', $plain);
        $this->assertStringContainsString("script-src 'nonce-n' 'strict-dynamic' 'wasm-unsafe-eval'", $crypto);
        $this->assertStringContainsString("worker-src 'self' blob:", $crypto);
        $this->assertStringNotContainsString('unsafe-eval\'', str_replace("'wasm-unsafe-eval'", '', $crypto));

        $shell = SecurityHeaders::shellPolicy('n', false);
        $this->assertStringContainsString("worker-src 'self' blob:", $shell);
        $this->assertStringContainsString("img-src 'self' blob:", $shell);
        $this->assertStringContainsString('trusted-types doxland doxland-nav', $shell);
        $this->assertStringNotContainsString('doxland-nav', $plain.$crypto);
        $this->assertStringNotContainsString('unsafe-eval\'', str_replace("'wasm-unsafe-eval'", '', $shell));

        $this->core('GET /pastes/'.self::ID.'/view', Http::response(['paste' => self::paste(), 'viewer' => self::viewer(), 'content' => self::highlighted([[['tx', 'x']]])]));
        $this->core('GET /pastes/'.self::ID.'/comments', Http::response(['items' => [], 'next' => null]));
        $this->core('GET /feed/home', Http::response(['pinned' => [], 'recent' => []]));
        $this->core('GET /archive', Http::response(['items' => [], 'next' => null]));
        foreach (['/p/'.self::ID, '/archive', '/verify', '/browse', '/tools/banner', '/', '/new', '/login', '/register'] as $path) {
            $policy = (string) $this->get($path)->headers->get('Content-Security-Policy');
            $this->assertStringContainsString("'wasm-unsafe-eval'", $policy, $path);
            $this->assertStringContainsString("worker-src 'self' blob:", $policy, $path);
            $this->assertStringContainsString('trusted-types doxland doxland-nav', $policy, $path);
        }
    }

    public function test_every_other_route_keeps_the_frame_ban(): void
    {
        $this->core('GET /feed/home', Http::response(['pinned' => [], 'recent' => []]));
        $response = $this->get('/');
        $response->assertHeader('X-Frame-Options', 'DENY');
        $this->assertStringContainsString("frame-ancestors 'none'", (string) $response->headers->get('Content-Security-Policy'));
        $response->assertHeader('Cross-Origin-Resource-Policy', 'same-origin');
        $this->assertContains('Cookie', $response->getVary());
    }

    public function test_review_tokens_are_validated_before_core_and_never_flashed(): void
    {
        $this->core('GET /pastes/'.self::ID.'/meta', Http::response(['paste' => self::paste(), 'viewer' => self::viewer()]));
        $fields = ['reason' => 'spam', 'details' => '', 'pow_challenge' => '', 'pow_nonce' => ''];
        $this->post('/p/'.self::ID.'/report', $fields + ['review_token' => str_repeat('A', 92)])->assertStatus(422)->assertDontSee(str_repeat('A', 92));
        $this->post('/p/'.self::ID.'/report', $fields + ['review_token' => str_repeat('A', 177).'B'])->assertStatus(422)->assertSessionMissing('_old_input')->assertDontSee(str_repeat('A', 92));
        $this->post('/p/'.self::ID.'/report', $fields + ['comment_id' => '0199a2b4-0000-7000-8000-000000000001', 'review_token' => str_repeat('A', 177).'Q'])->assertStatus(422);
        $this->assertSame([], $this->coreRequests('POST /reports'));
        $this->assertStringNotContainsString(str_repeat('A', 92), json_encode(session()->all()) ?: '');

        $this->core('POST /reports', Http::response(['report' => ['id' => '0199a2b4-0000-7000-8000-000000000002', 'status' => 'open']], 201));
        $token = str_repeat('A', 177).'Q';
        $this->post('/p/'.self::ID.'/report', $fields + ['review_token' => $token])->assertRedirect('/p/'.self::ID);
        [$request] = $this->coreRequests('POST /reports');
        $this->assertSame($token, $this->coreBody($request)['review_token']);
        $this->core('POST /reports', self::coreError(422, 'invalid', ['fields' => ['review_token' => ['invalid']]]));
        $this->post('/p/'.self::ID.'/report', $fields + ['review_token' => $token])->assertStatus(422)->assertDontSee($token);
        $this->assertStringNotContainsString($token, json_encode(session()->all()) ?: '');
    }

    public function test_encrypted_comments_are_sent_verbatim_and_validated_as_envelopes(): void
    {
        $this->withoutMiddleware(EnsureSessionIsValid::class);
        $this->actingAs(self::user());
        $envelope = str_repeat('Ab-_', 150);
        $this->core('POST /pastes/'.self::ID.'/comments', Http::response(['comment' => self::comment(['body' => '', 'envelope' => $envelope])], 201));
        $this->post('/p/'.self::ID.'/comments', ['body' => $envelope, 'encrypted' => '1', 'form_token' => $this->formToken('comment')])->assertRedirect('/p/'.self::ID.'#c-0199a2b4-0000-7000-8000-00000000c001');
        [$request] = $this->coreRequests('POST /pastes/'.self::ID.'/comments');
        $this->assertSame(['body' => $envelope, 'parent_id' => null], $this->coreBody($request));
        foreach ([' '.$envelope, str_repeat('A', 490), $envelope."\n", str_repeat('A', 11_073)] as $bad) {
            $this->post('/p/'.self::ID.'/comments', ['body' => $bad, 'encrypted' => '1', 'form_token' => $this->formToken('comment')])->assertRedirect('/p/'.self::ID.'#comments');
        }
        $this->assertCount(1, $this->coreRequests('POST /pastes/'.self::ID.'/comments'));
        $this->post('/p/'.self::ID.'/comments', ['body' => $envelope, 'form_token' => $this->formToken('comment')])->assertRedirect('/p/'.self::ID.'#c-0199a2b4-0000-7000-8000-00000000c001')->assertSessionHas('notice.type', 'ok');
        $this->core('POST /pastes/'.self::ID.'/comments', Http::response(['comment' => self::comment(['body' => '', 'envelope' => $envelope])], 201));
        $this->post('/p/'.self::ID.'/comments', ['body' => 'plain text', 'form_token' => $this->formToken('comment')])->assertStatus(503);
        $this->core('POST /pastes/'.self::ID.'/comments', self::coreError(422, 'invalid', ['fields' => ['body' => ['encrypted_comment_required']]]));
        $this->post('/p/'.self::ID.'/comments', ['body' => 'plain text', 'form_token' => $this->formToken('comment')])->assertRedirect('/p/'.self::ID.'#comments')->assertSessionHas('comment_draft', '');
    }

    public function test_the_integrity_manifest_is_parsed_strictly(): void
    {
        $assets = [['path' => '/build/assets/a-1.js', 'sha256' => str_repeat('a', 64), 'sri' => 'sha384-'.str_repeat('A', 64)], ['path' => '/build/assets/b-2.css', 'sha256' => str_repeat('b', 64), 'sri' => 'sha384-'.str_repeat('B', 64)]];
        $digest = hash('sha256', str_repeat('a', 64)." /build/assets/a-1.js\n".str_repeat('b', 64)." /build/assets/b-2.css\n");
        $manifest = IntegrityManifest::parse((string) json_encode(['version' => '1.2.0', 'commit' => str_repeat('c', 40), 'built_at' => '2026-10-31T09:00:00Z', 'assets' => $assets, 'digest' => $digest]));
        $this->assertNotNull($manifest);
        $this->assertTrue($manifest->digestValid);
        $this->assertSame('sha384-'.str_repeat('A', 64), $manifest->sri('/build/assets/a-1.js'));
        $this->assertFalse(IntegrityManifest::parse((string) json_encode(['version' => '1.2.0', 'commit' => str_repeat('c', 40), 'built_at' => '2026-10-31T09:00:00Z', 'assets' => $assets, 'digest' => str_repeat('0', 64)]))?->digestValid);
        foreach ([
            ['assets' => array_reverse($assets)],
            ['assets' => [['path' => '/build/assets/../../.env', 'sha256' => str_repeat('a', 64), 'sri' => 'sha384-'.str_repeat('A', 64)]]],
            ['assets' => [['path' => '/build/assets/a.js', 'sha256' => str_repeat('a', 64), 'sri' => 'sha256-'.str_repeat('A', 43)]]],
            ['commit' => 'main'],
        ] as $override) {
            $this->assertNull(IntegrityManifest::parse((string) json_encode($override + ['version' => '1.2.0', 'commit' => str_repeat('c', 40), 'built_at' => '2026-10-31T09:00:00Z', 'assets' => $assets, 'digest' => $digest])));
        }
        $this->assertNull(IntegrityManifest::parse('[]'));
        $this->assertNull(IntegrityManifest::parse('{'));
    }

    public function test_subresource_attributes_fail_closed_in_production(): void
    {
        $directory = $this->stateDirectory();
        @mkdir($directory, 0700, true);
        $path = $directory.'/integrity.json';
        file_put_contents($path, (string) json_encode(['version' => '1', 'commit' => str_repeat('c', 40), 'built_at' => '2026-10-31T09:00:00Z', 'digest' => str_repeat('0', 64), 'assets' => [['path' => '/build/assets/a-1.js', 'sha256' => str_repeat('a', 64), 'sri' => 'sha384-'.str_repeat('A', 64)]]]));
        $strict = new Subresources($path, true);
        $this->assertSame(['integrity' => 'sha384-'.str_repeat('A', 64), 'crossorigin' => 'anonymous'], $strict->attributes('http://127.0.0.1/build/assets/a-1.js'));
        $this->assertSame(['integrity' => IntegrityManifest::NEVER_MATCHES, 'crossorigin' => 'anonymous'], $strict->attributes('http://127.0.0.1/build/assets/unknown.js'));
        $this->assertSame(['integrity' => 'sha384-'.str_repeat('C', 64), 'crossorigin' => 'anonymous'], $strict->attributes('http://127.0.0.1/build/assets/unknown.js', ['integrity' => 'sha384-'.str_repeat('C', 64)]));
        $this->assertSame([], (new Subresources($directory.'/missing.json', false))->attributes('http://127.0.0.1/build/assets/a-1.js'));
    }

    public function test_feed_and_embed_paths_are_recognised_before_routing(): void
    {
        $this->core('GET /pastes/'.self::ID.'/embed', Http::response(['paste' => self::paste(), 'content' => self::highlighted([[['tx', 'x']]]), 'truncated' => false]));
        $response = $this->withCookie('doxland_locale', 'tr')->withHeader('Accept-Language', 'en-US')->get('/p/'.self::ID.'/embed');
        $response->assertHeader('Content-Language', 'en');
        $response->assertHeader('Vary', 'Accept-Language');
        $cached = $this->withCookie('doxland_session', 'someone')->get('/p/'.self::ID.'/embed')->assertOk();
        $cached->assertHeader('Cache-Control', 'max-age=60, public');
        $cached->assertHeader('X-Robots-Tag', 'noindex');
        $cached->assertHeaderMissing('X-Frame-Options');
        $this->assertCount(1, $this->coreRequests('GET /pastes/'.self::ID.'/embed'));
        $this->assertContains('paste.embed', PageCache::COOKIE_BLIND);
        $this->assertSame(10, PageCache::ROUTES['paste.embed']);
        $this->assertNull(PageCache::storedHeaders(['Set-Cookie' => 'x']));
        $this->assertNull(PageCache::storedHeaders(['Cache-Control' => 'public, max-age=60, evil']));
        $this->assertSame(['Cache-Control' => 'private, max-age=60'], PageCache::storedHeaders(['Cache-Control' => 'private, max-age=60']));
    }

    public function test_site_urls_are_built_from_a_validated_app_url(): void
    {
        config(['app.url' => 'https://Doxland.Example:443/']);
        $this->assertSame('https://doxland.example', SiteUrl::base());
        $this->assertSame('https://doxland.example/p/'.self::ID, SiteUrl::paste(self::ID));
        $this->assertFalse(SiteUrl::hostIsIpLiteral());
        config(['app.url' => 'http://[::1]:21080']);
        $this->assertTrue(SiteUrl::hostIsIpLiteral());
        foreach (['javascript:alert(1)', 'https://doxland.example/sub', 'https://user@doxland.example', 'https://doxländ.example'] as $bad) {
            config(['app.url' => $bad]);
            try {
                SiteUrl::base();
                $this->fail('accepted '.$bad);
            } catch (MisconfiguredService) {
                $this->addToAssertionCount(1);
            }
        }
    }

    public function test_job_error_codes_cover_every_code_core_writes(): void
    {
        $sources = [base_path('../core/crates/doxland-core/src/jobs.rs'), base_path('../core/crates/doxland-store/src/jobs.rs')];
        $codes = [];
        foreach ($sources as $source) {
            $text = is_file($source) ? (string) file_get_contents($source) : '';
            preg_match_all('/Failure\("([a-z_]+)"\)|LEASE_EXPIRED: &str = "([a-z_]+)"/', $text, $matches);
            foreach ([...$matches[1], ...$matches[2]] as $code) {
                if ($code !== '') {
                    $codes[$code] = true;
                }
            }
        }
        $this->assertNotSame([], $codes);
        foreach (array_keys($codes) as $code) {
            $this->assertContains($code, Job::ERRORS);
        }
        $this->assertContains('trending_failed', Job::ERRORS);
        $this->assertContains('stats_failed', Job::ERRORS);
    }
}
