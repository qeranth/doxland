<?php

declare(strict_types=1);

namespace Tests\Feature\Round7;

use App\Auth\Middleware\EnsureSessionIsValid;
use App\Console\Commands\KeysRewrap;
use App\Core\Signer;
use App\Keyd\Domain;
use App\Keyd\Keyd;
use App\Keyd\LocalKeyd;
use App\Seal\ObjectKeys;
use App\Support\Clock;
use App\Support\Http\Secrets;
use App\Support\MaskedTokens;
use App\Support\Metrics;
use App\Support\PageId;
use App\Support\StateFile;
use Illuminate\Foundation\Testing\RefreshDatabase;
use Illuminate\Http\Client\Request;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Facades\Http;
use Illuminate\Testing\PendingCommand;
use InvalidArgumentException;
use Tests\Feature\Public\Concerns\FakesCore;
use Tests\TestCase;

final class ResponsePolicyTest extends TestCase
{
    use FakesCore;
    use RefreshDatabase;

    public function test_guest_pages_answer_matching_validators_with_an_empty_304_and_no_policy(): void
    {
        $first = $this->get('/tos')->assertOk();
        $etag = (string) $first->headers->get('ETag');
        $this->assertMatchesRegularExpression('#\AW/"[A-Za-z0-9_-]{32}"\z#', $etag);
        $this->assertSame($etag, $this->get('/tos')->headers->get('ETag'));

        $before = $this->metric('doxland_web_etag_total', ['result' => 'not_modified']);
        $cached = $this->withHeader('If-None-Match', 'W/"other", '.$etag)->get('/tos')->assertStatus(304);
        $this->assertSame('', $cached->getContent());
        $this->assertSame($etag, $cached->headers->get('ETag'));
        $this->assertSame('no-cache, private', $cached->headers->get('Cache-Control'));
        $this->assertFalse($cached->headers->has('Content-Security-Policy'));
        $this->assertSame([], $cached->headers->getCookies());
        $this->assertSame($before + 1, $this->metric('doxland_web_etag_total', ['result' => 'not_modified']));
        $this->flushHeaders();
        $this->withHeader('If-None-Match', 'W/"stale"')->get('/tos')->assertOk();
        $this->flushHeaders();
        $this->withHeader('If-None-Match', '*')->get('/tos')->assertStatus(304);
    }

    public function test_pages_with_one_time_tokens_or_a_signed_in_viewer_carry_no_validator(): void
    {
        $this->assertFalse($this->get('/new')->assertOk()->headers->has('ETag'));
        $this->withoutMiddleware(EnsureSessionIsValid::class);
        $this->actingAs(self::user());
        $signed = $this->get('/tos')->assertOk();
        $this->assertFalse($signed->headers->has('ETag'));
        $this->assertSame('no-store, private', $signed->headers->get('Cache-Control'));
        $this->withHeader('If-None-Match', '*')->get('/tos')->assertOk();
    }

    public function test_masked_tokens_differ_on_every_render_but_unmask_to_the_same_session_token(): void
    {
        $this->withoutMiddleware(EnsureSessionIsValid::class);
        $this->actingAs(self::user());
        $tokens = [];
        foreach ([1, 2] as $render) {
            $html = (string) $this->get('/tos')->getContent();
            $this->assertSame(1, preg_match('#<meta name="csrf-token" content="([A-Za-z0-9_-]+)">#', $html, $match), (string) $render);
            $tokens[] = ($match[1] ?? '');
        }
        $this->assertNotSame($tokens[0], $tokens[1]);
        $session = (string) session()->token();
        $this->assertSame($session, MaskedTokens::unmask($tokens[0]));
        $this->assertSame($session, MaskedTokens::unmask($tokens[1]));
        $this->assertStringNotContainsString($session, (string) $this->get('/tos')->getContent());
    }

    public function test_secret_answers_are_marked_uncompressible_and_the_marker_never_leaks_elsewhere(): void
    {
        $this->core('POST /pastes', Http::response(['paste' => self::paste(['id' => 'New000000001', 'owner_id' => null, 'owner_name' => null]), 'delete_token' => 'dlt_'.str_repeat('A', 43)], 201));
        $before = $this->metric('doxland_web_compressed_total', ['outcome' => 'secret']);
        $token = $this->post('/new', ['form_token' => $this->formToken(), 'title' => 'x', 'content' => "x\n", 'syntax' => 'auto', 'expiry' => '1d', 'visibility' => 'public', 'encrypted' => '0'])->assertOk();
        $token->assertHeader(Secrets::HEADER, 'no')->assertHeader('Cache-Control', 'no-store, private');
        $this->assertFalse($token->headers->has('ETag'));
        $this->assertSame($before + 1, $this->metric('doxland_web_compressed_total', ['outcome' => 'secret']));
        $this->assertFalse($this->get('/tos')->headers->has(Secrets::HEADER));
        $this->assertFalse($this->get('/j/recent')->headers->has(Secrets::HEADER));
    }

    public function test_core_calls_made_for_an_html_page_carry_a_signed_page_id_and_json_calls_do_not(): void
    {
        $this->core('GET /pastes/Ab3dE5gH9jK1/view', Http::response(['paste' => self::paste(), 'viewer' => self::viewer(), 'content' => self::highlighted([[['tx', 'x']]])]));
        $this->core('GET /pastes/Ab3dE5gH9jK1/peek', Http::response(['paste' => self::paste(), 'lines' => ['x'], 'more' => false]));
        $this->get('/p/Ab3dE5gH9jK1')->assertOk();
        $this->getJson('/j/peek/Ab3dE5gH9jK1');
        [$view] = $this->coreRequests('GET /pastes/Ab3dE5gH9jK1/view');
        $page = self::header($view, PageId::HEADER);
        $this->assertMatchesRegularExpression('/\A[A-Za-z0-9_-]{22}\z/', $page);
        $this->assertTrue(self::signedWith($view, $page));
        $this->assertFalse(self::signedWith($view, null));
        foreach ($this->coreRequests('GET /pastes/Ab3dE5gH9jK1/peek') as $peek) {
            $this->assertSame('', self::header($peek, PageId::HEADER));
        }
        $this->assertGreaterThan(0, $this->histogramCount('doxland_web_page_seconds', ['route' => 'paste.show']));
        $this->assertGreaterThan(0, $this->histogramCount('doxland_web_core_call_seconds', ['method' => 'get']));
    }

    public function test_counters_spill_to_the_state_file_while_valkey_is_down_and_flush_once_it_is_back(): void
    {
        $this->freezeTime();
        $now = Clock::now();
        if (! is_dir($this->stateDirectory())) {
            mkdir($this->stateDirectory(), 0700, true);
        }
        file_put_contents(config()->string('doxland.valkey_health_file'), json_encode(['down_until' => $now + 2.0, 'last_ping' => $now], JSON_PRESERVE_ZERO_FRACTION));
        $field = Metrics::field('doxland_web_degraded_total', ['part' => 'scanner']);
        $stored = $this->metric('doxland_web_degraded_total', ['part' => 'scanner']);
        $metrics = $this->app->make(Metrics::class);
        $metrics->increment('doxland_web_degraded_total', ['part' => 'scanner']);
        $metrics->degraded('scanner', 'unit_test');
        $spilled = (new StateFile(config()->string('doxland.metrics_spill_file')))->read();
        $this->assertIsArray($spilled['counts'] ?? null);
        $this->assertSame(2, $spilled['counts'][$field] ?? null);
        $this->assertSame($stored, $this->metric('doxland_web_degraded_total', ['part' => 'scanner']));
        $this->assertStringNotContainsString($field.' ', $metrics->render());

        $this->travel(5)->seconds();
        $this->app->forgetScopedInstances();
        $this->app->make(Metrics::class)->increment('doxland_web_degraded_total', ['part' => 'scanner']);
        $this->assertSame($stored + 3, $this->metric('doxland_web_degraded_total', ['part' => 'scanner']));
        $this->assertSame([], (new StateFile(config()->string('doxland.metrics_spill_file')))->read()['counts'] ?? []);
        $this->assertStringContainsString($field.' '.($stored + 3), $this->app->make(Metrics::class)->render());

        $this->expectException(InvalidArgumentException::class);
        $metrics->degraded('nowhere', 'x');
    }

    public function test_static_pages_render_without_form_tokens_while_the_key_service_is_sealed(): void
    {
        $keyd = app(Keyd::class);
        $this->assertInstanceOf(LocalKeyd::class, $keyd);
        $before = $this->metric('doxland_web_degraded_total', ['part' => 'keyd']);
        $keyd->seal();
        $page = $this->get('/tos')->assertOk();
        $this->assertDoesNotMatchRegularExpression('/name="_token" value="[A-Za-z0-9_-]{8,}"/', (string) $page->getContent());
        $this->assertGreaterThan($before, $this->metric('doxland_web_degraded_total', ['part' => 'keyd']));
        $keyd->unseal();
        $this->assertMatchesRegularExpression('/name="_token" value="[A-Za-z0-9_-]{8,}"/', (string) $this->get('/privacy')->assertOk()->getContent());
    }

    public function test_rewrap_moves_every_older_key_to_the_current_generation_and_reports_what_is_left(): void
    {
        $keyd = $this->keyd();
        $old = [];
        foreach (['a1', 'a2', 'a3'] as $ref) {
            $key = $keyd->newDataKey(Domain::User->value, $ref);
            $old[$ref] = $key->wrapped->wrapped;
            DB::insert('INSERT INTO object_keys (domain, ref, gen, wrapped) VALUES (?, ?, ?, ?)', [Domain::User->value, $ref, $key->wrapped->generation(), ObjectKeys::bytea($key->wrapped->wrapped)]);
        }
        $keyd->rotate();
        $current = $keyd->rotate();
        DB::update("UPDATE object_keys SET gen = 2 WHERE ref = 'a3'");

        $count = fn (string $result): int => $this->metric('doxland_keys_rewrap_total', ['service' => 'web', 'result' => $result]);
        $before = ['rewrapped' => $count('rewrapped'), 'failed' => $count('failed'), 'paused' => $count('paused'), 'backing_off' => $count('backing_off')];
        $this->rewrapCommand('doxland:keys-rewrap')->assertFailed();
        $this->assertSame([$current, $current, 2], array_map(static fn (mixed $gen): int => is_numeric($gen) ? (int) $gen : -1, DB::table('object_keys')->orderBy('ref')->pluck('gen')->all()));
        $this->assertNotSame($old['a1'], ObjectKeys::bytes(DB::table('object_keys')->where('ref', 'a1')->value('wrapped')));
        $this->assertSame($before['rewrapped'] + 2, $count('rewrapped'));
        $this->assertSame($before['failed'] + 1, $count('failed'));
        $this->assertSame([['name' => 'doxland_keys_rewrap_remaining', 'labels' => ['service' => 'web'], 'value' => 1]], KeysRewrap::gauges());

        DB::delete("DELETE FROM object_keys WHERE ref = 'a3'");
        $this->rewrapCommand('doxland:keys-rewrap')->assertSuccessful();
        $this->assertSame([['name' => 'doxland_keys_rewrap_remaining', 'labels' => ['service' => 'web'], 'value' => 0]], KeysRewrap::gauges());

        $keyd->seal();
        $this->rewrapCommand('doxland:keys-rewrap')->assertFailed();
        $this->assertSame($before['paused'] + 1, $count('paused'));
        $this->rewrapCommand('doxland:keys-rewrap')->assertSuccessful();
        $this->assertSame($before['backing_off'] + 1, $count('backing_off'));
        $this->rewrapCommand('doxland:keys-rewrap', ['--force' => true])->assertFailed();
    }

    /** @param array<string, bool> $options */
    private function rewrapCommand(string $command, array $options = []): PendingCommand
    {
        $pending = $this->artisan($command, $options);
        $this->assertInstanceOf(PendingCommand::class, $pending);

        return $pending;
    }

    /** @param array<string, string> $labels */
    private function histogramCount(string $name, array $labels): int
    {
        $text = $this->app->make(Metrics::class)->render();
        $needle = $name.'_count{'.implode(',', array_map(static fn (string $key, string $value): string => $key.'="'.$value.'"', array_keys($labels), $labels)).'} ';
        foreach (explode("\n", $text) as $line) {
            if (str_starts_with($line, $needle)) {
                return (int) mb_substr($line, mb_strlen($needle));
            }
        }

        return 0;
    }

    private static function signedWith(Request $request, ?string $page): bool
    {
        $url = parse_url($request->url());
        $key = hex2bin(self::KEY_HEX);

        return is_string($key) && hash_equals(hash_hmac('sha256', Signer::canonicalString(
            $request->method(),
            (string) ($url['path'] ?? ''),
            Signer::canonicalQuery((string) ($url['query'] ?? '')),
            self::header($request, 'X-Doxland-Timestamp'),
            self::header($request, 'X-Doxland-Nonce'),
            self::header($request, 'X-Doxland-Key-Id'),
            self::header($request, 'X-Doxland-Actor'),
            self::header($request, 'X-Doxland-Actor-Name'),
            self::header($request, 'X-Doxland-Client-Ip'),
            $request->body(),
            Signer::ALGORITHM,
            $page,
        ), $key), self::header($request, 'X-Doxland-Signature'));
    }
}
