<?php

declare(strict_types=1);

namespace Tests\Feature\Security;

use App\Auth\Middleware\EnsureSessionIsValid;
use App\Core\Actor;
use App\Core\CoreClient;
use App\Core\CoreUnavailable;
use App\Support\Clock;
use App\Support\Deadline;
use App\Support\I18n\Locales;
use App\Support\Internal\CircuitBreaker;
use App\Support\StateFile;
use App\Support\StateFileUnavailable;
use Illuminate\Log\Events\MessageLogged;
use Illuminate\Support\Facades\Http;
use Illuminate\Support\Facades\Log;
use Tests\Feature\Public\Concerns\FakesCore;
use Tests\TestCase;

final class Round2HardeningTest extends TestCase
{
    use FakesCore;

    private const DELETE_TOKEN = 'dlt_AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA';

    private const ID = 'Ab3dE5gH9jK1';

    private const COMMENT = '0199a2b4-0000-7000-8000-00000000c001';

    /** @return array<string, string> */
    private static function pasteFields(string $token): array
    {
        return [
            'form_token' => $token,
            'title' => 'hello',
            'content' => "print(1)\n",
            'syntax' => 'python',
            'expiry' => '1d',
            'visibility' => 'public',
            'comments_enabled' => '1',
            'encrypted' => '0',
        ];
    }

    private function client(): CoreClient
    {
        $this->app->make(Deadline::class)->begin(null, false);

        return $this->app->make(CoreClient::class);
    }

    public function test_a_duplicate_paste_submission_shows_the_delete_token_at_most_once_more(): void
    {
        $this->core('POST /pastes', Http::response([
            'paste' => self::paste(['id' => 'Dup000000001', 'owner_id' => null, 'owner_name' => null]),
            'delete_token' => self::DELETE_TOKEN,
        ], 201));
        $token = $this->formToken();
        $this->post('/new', self::pasteFields($token))->assertOk()->assertViewHas('token', self::DELETE_TOKEN);
        $this->post('/new', self::pasteFields($token))->assertOk()->assertViewHas('token', self::DELETE_TOKEN);

        $again = $this->post('/new', self::pasteFields($token))->assertStatus(303)->assertRedirect('/p/Dup000000001/token');
        $this->assertStringNotContainsString(self::DELETE_TOKEN, (string) $again->getContent());
        $this->assertCount(2, $this->coreRequests('POST /pastes'));
    }

    public function test_a_replay_that_core_answers_with_a_new_paste_withdraws_it_and_shows_no_token(): void
    {
        $warnings = [];
        Log::listen(static function (MessageLogged $event) use (&$warnings): void {
            if (($event->context['event'] ?? null) === 'form_replay_duplicate') {
                $warnings[] = [$event->level, $event->context['outcome'] ?? null];
            }
        });
        foreach (['withdrawn' => Http::response(null, 204), 'kept' => self::coreError(429, 'rate_limited', ['retry_after' => 5])] as $outcome => $delete) {
            $this->core('POST /pastes', Http::response(['paste' => self::paste(['id' => 'Dup000000001', 'owner_id' => null, 'owner_name' => null]), 'delete_token' => self::DELETE_TOKEN], 201));
            $token = $this->formToken();
            $this->post('/new', self::pasteFields($token))->assertOk()->assertViewHas('id', 'Dup000000001');
            $this->core('POST /pastes', Http::response(['paste' => self::paste(['id' => 'New000000009', 'owner_id' => null, 'owner_name' => null]), 'delete_token' => self::DELETE_TOKEN], 201));
            $this->core('POST /pastes/New000000009/delete', $delete);
            $replay = $this->post('/new', self::pasteFields($token))->assertStatus(303)->assertRedirect('/p/Dup000000001/token');
            $this->assertStringNotContainsString(self::DELETE_TOKEN, (string) $replay->getContent());
            $this->assertSame(['delete_token' => self::DELETE_TOKEN], $this->coreBody($this->coreRequests('POST /pastes/New000000009/delete')[0]), $outcome);
        }
        $this->assertSame([['warning', 'withdrawn'], ['warning', 'kept']], $warnings);
    }

    public function test_a_duplicate_comment_submission_lands_on_the_stored_comment(): void
    {
        $this->withoutMiddleware(EnsureSessionIsValid::class);
        $this->actingAs(self::user());
        $this->core('POST /pastes/'.self::ID.'/comments', Http::response(['comment' => self::comment()], 201));
        $token = $this->formToken('comment');
        $this->post('/p/'.self::ID.'/comments', ['form_token' => $token, 'body' => 'first'])->assertRedirect('/p/'.self::ID.'#c-'.self::COMMENT);
        $this->post('/p/'.self::ID.'/comments', ['form_token' => $token, 'body' => 'first'])
            ->assertRedirect('/p/'.self::ID.'#c-'.self::COMMENT)->assertSessionHas('notice.type', 'info');
        $this->assertCount(1, $this->coreRequests('POST /pastes/'.self::ID.'/comments'));
    }

    public function test_a_breaker_opened_in_the_future_keeps_core_off_for_at_most_its_open_period(): void
    {
        $this->freezeTime();
        $file = config()->string('doxland.core.breaker_file');
        mkdir(dirname($file), 0700, true);
        file_put_contents($file, json_encode([
            'state' => CircuitBreaker::OPEN,
            'buckets' => [],
            'opened_at' => Clock::now() + 3600.0,
            'open_for' => CircuitBreaker::OPEN_SECONDS,
            'probe_at' => 0.0,
            'successes' => 0,
        ], JSON_PRESERVE_ZERO_FRACTION | JSON_THROW_ON_ERROR));
        $actor = Actor::anonymous('203.0.113.7');

        try {
            $this->client()->get('/stats', [], $actor);
            $this->fail('an open breaker let a call through');
        } catch (CoreUnavailable $exception) {
            $this->assertSame('breaker_open', $exception->reason);
            $this->assertSame(CircuitBreaker::OPEN_SECONDS, $exception->retryAfter);
        }

        $this->travel(CircuitBreaker::OPEN_SECONDS)->seconds();
        $this->assertTrue($this->client()->get('/stats', [], $actor)->ok());
        $this->assertCount(1, $this->coreRequests('GET /stats'));
    }

    public function test_a_held_state_lock_is_awaited_only_briefly_and_never_blocks_core_calls(): void
    {
        $file = config()->string('doxland.core.breaker_file');
        mkdir(dirname($file), 0700, true);
        $holder = fopen($file.'.lock', 'c');
        $this->assertIsResource($holder);
        $this->assertTrue(flock($holder, LOCK_EX | LOCK_NB));
        try {
            $started = microtime(true);
            try {
                (new StateFile($file))->update(static fn (array $state): array => [null, true]);
                $this->fail('a held lock was taken a second time');
            } catch (StateFileUnavailable $exception) {
                $this->assertSame('lock', $exception->stage);
            }
            $this->assertLessThan(2.0, microtime(true) - $started);
            $this->assertTrue($this->client()->get('/stats', [], Actor::anonymous('203.0.113.7'))->ok());
        } finally {
            flock($holder, LOCK_UN);
            fclose($holder);
        }
        $this->assertTrue((new StateFile($file))->update(static fn (array $state): array => [null, true]));
    }

    public function test_every_locale_escapes_its_translations_and_its_island_cannot_leave_the_script_element(): void
    {
        $this->core('GET /feed/home', Http::response(['pinned' => [], 'recent' => []]));
        $hostile = "</script><!-- \u{2028}<script>alert(2)</script> & 'x'";
        $translator = app('translator');
        $locales = $this->app->make(Locales::class)->all();
        $this->assertCount(27, $locales);
        foreach ($locales as $locale) {
            $this->assertIsString($translator->get('common.tagline', [], $locale->code));
            $this->assertIsString($translator->get('client.copyBlock', [], $locale->code));
            $translator->addLines(['common.tagline' => '<script>alert(1)</script> & "q"', 'client.copyBlock' => $hostile], $locale->code);

            $html = (string) $this->withUnencryptedCookie('doxland_locale', $locale->code)->get('/')->assertOk()->getContent();
            $this->assertStringContainsString('<html lang="'.$locale->lang.'" dir="'.$locale->dir.'"', $html);
            $this->assertStringNotContainsString('<script>alert', $html, $locale->code);
            $this->assertStringContainsString('&lt;script&gt;alert(1)&lt;/script&gt; &amp; &quot;q&quot;', $html, $locale->code);
            $this->assertSame(1, preg_match('#<script type="application/json" id="doxland-i18n" nonce="[A-Za-z0-9+/]{22}==">(.*?)</script>#s', $html, $match));
            $raw = $match[1] ?? '';
            $this->assertSame(0, preg_match('/[<>&\'\x{2028}\x{2029}]/u', $raw), $locale->code);
            $data = json_decode($raw, true, 8, JSON_THROW_ON_ERROR);
            $this->assertIsArray($data);
            $this->assertSame($locale->lang, $data['locale'] ?? null);
            $messages = $data['messages'] ?? null;
            $this->assertIsArray($messages);
            $this->assertSame($hostile, $messages['copyBlock'] ?? null);
        }
    }

    public function test_cached_pages_are_never_shared_between_origins(): void
    {
        $this->core('GET /archive', Http::response(['items' => [self::paste()], 'next' => null]));

        $this->withHeader('X-Forwarded-Port', '8443')->get('http://127.0.0.1/archive')->assertOk()->assertSee('http://127.0.0.1:8443/p/'.self::ID, false);
        $this->flushHeaders();
        $this->get('http://127.0.0.1/archive')->assertOk()->assertDontSee(':8443', false)->assertSee('http://127.0.0.1/p/'.self::ID, false);
        $this->get('http://127.0.0.1/archive')->assertOk()->assertDontSee(':8443', false);
        $this->withHeader('X-Forwarded-Port', '8443')->get('http://127.0.0.1/archive')->assertOk()->assertSee('http://127.0.0.1:8443/p/'.self::ID, false);
        $this->assertCount(2, $this->coreRequests('GET /archive'));
    }
}
