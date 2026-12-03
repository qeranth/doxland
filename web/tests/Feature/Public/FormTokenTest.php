<?php

declare(strict_types=1);

namespace Tests\Feature\Public;

use App\Auth\Middleware\EnsureSessionIsValid;
use App\Support\FormTokens;
use App\Support\MaskedTokens;
use Illuminate\Http\Client\Request;
use Illuminate\Support\Facades\Http;
use Illuminate\Support\Facades\Redis;
use Illuminate\Support\Sleep;
use Tests\Feature\Public\Concerns\FakesCore;
use Tests\TestCase;

final class FormTokenTest extends TestCase
{
    use FakesCore;

    private const DELETE_TOKEN = 'dlt_AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA';

    private const ID = 'Ab3dE5gH9jK1';

    /**
     * @param  array<string, string>  $overrides
     * @return array<string, string>
     */
    private static function fields(string $token, array $overrides = []): array
    {
        return array_merge([
            'form_token' => $token,
            'title' => 'hello',
            'content' => "print(1)\n",
            'syntax' => 'python',
            'expiry' => '1d',
            'visibility' => 'public',
            'comments_enabled' => '1',
            'encrypted' => '0',
        ], $overrides);
    }

    /** @param 'paste'|'comment'|'edit'|'collection'|'appeal'|'checkout'|'bio'|'banner' $form */
    private function replayKey(string $masked, string $form = 'paste'): string
    {
        $checked = $this->app->make(FormTokens::class)->check($form, $masked);
        $this->assertIsArray($checked);

        return 'form:'.$checked['tag'];
    }

    /** @param 'paste'|'comment'|'edit'|'collection'|'appeal'|'checkout'|'bio'|'banner' $form */
    private function redisValue(string $masked, string $form = 'paste'): mixed
    {
        return Redis::connection()->command('get', [$this->replayKey($masked, $form)]);
    }

    /** @param 'paste'|'comment'|'edit'|'collection'|'appeal'|'checkout'|'bio'|'banner' $form */
    private function setRedis(string $masked, string $value, string $form = 'paste'): void
    {
        Redis::connection()->command('set', [$this->replayKey($masked, $form), $value, 'EX', 60]);
    }

    private function created(string $id = 'New000000001', ?string $deleteToken = self::DELETE_TOKEN): void
    {
        $this->core('POST /pastes', Http::response([
            'paste' => self::paste(['id' => $id, 'owner_id' => null, 'owner_name' => null]),
            'delete_token' => $deleteToken,
        ], 201));
    }

    public function test_the_form_carries_a_fresh_masked_token_and_stores_nothing(): void
    {
        $first = $this->get('/new')->assertOk();
        $second = $this->get('/new')->assertOk();
        $raw = $first->viewData('formToken');
        $this->assertIsString($raw);
        $this->assertMatchesRegularExpression(FormTokens::TOKEN, $raw);
        $this->assertNotSame($raw, $second->viewData('formToken'));
        $html = (string) $first->getContent();
        $this->assertStringNotContainsString($raw, $html);
        $this->assertSame(1, preg_match('/name="form_token" value="([A-Za-z0-9_-]+)"/', $html, $match));
        $this->assertSame($raw, MaskedTokens::unmask(($match[1] ?? '')));
        $this->assertSame([], $first->headers->getCookies());
        $this->assertNull($this->app->make(FormTokens::class)->check('comment', ($match[1] ?? '')));
    }

    public function test_a_missing_foreign_malformed_or_unmasked_token_re_renders_without_calling_core(): void
    {
        $comment = $this->formToken('comment');
        $raw = $this->rawFormToken();
        $tampered = MaskedTokens::mask(substr_replace($raw, $raw[10] === 'A' ? 'B' : 'A', 10, 1));
        foreach ([null, '', 'short', $raw, str_repeat('A', 86), $comment, $tampered, MaskedTokens::mask(str_repeat('A', 43))] as $token) {
            $fields = self::fields('');
            if ($token === null) {
                unset($fields['form_token']);
            } else {
                $fields['form_token'] = $token;
            }
            $response = $this->post('/new', $fields)->assertStatus(422);
            $this->assertSame(['form_token' => ['form_expired']], $response->viewData('fieldErrors'));
            $values = $response->viewData('values');
            $this->assertIsArray($values);
            $this->assertSame('hello', $values['title']);
        }
        $this->assertSame([], $this->coreRequests('POST /pastes'));
    }

    public function test_tokens_are_bound_to_the_account_that_received_them(): void
    {
        $this->withoutMiddleware(EnsureSessionIsValid::class);
        $this->actingAs(self::user('user', 'alice_01'));
        $token = $this->formToken();
        $bob = self::user('user', 'bob_02');
        $bob->forceFill(['id' => '0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4b6c']);
        $this->actingAs($bob)->post('/new', self::fields($token))->assertStatus(422)->assertViewHas('fieldErrors', ['form_token' => ['form_expired']]);
        $this->assertSame([], $this->coreRequests('POST /pastes'));
    }

    public function test_tokens_expire_after_two_hours(): void
    {
        $this->freezeTime();
        $old = $this->formToken();
        $this->travel(FormTokens::TTL + 1)->seconds();
        $this->post('/new', self::fields($old))->assertStatus(422);
        $this->assertSame([], $this->coreRequests('POST /pastes'));
    }

    public function test_a_successful_create_records_the_result_with_the_raw_tokens_idempotency_key(): void
    {
        $this->created();
        $token = $this->formToken();
        $this->post('/new', self::fields($token))->assertOk()->assertViewIs('paste.token')->assertViewHas('token', self::DELETE_TOKEN);
        $this->assertSame('paste:New000000001', $this->redisValue($token));
        [$request] = $this->coreRequests('POST /pastes');
        $this->assertSame(FormTokens::idempotencyKey((string) MaskedTokens::unmask($token)), $this->coreBody($request)['idempotency_key']);
    }

    public function test_a_duplicate_anonymous_submission_replays_the_delete_token_once_through_core(): void
    {
        $this->created('Dup000000001');
        $token = $this->formToken();
        $this->post('/new', self::fields($token))->assertOk()->assertViewHas('token', self::DELETE_TOKEN);
        $this->post('/new', self::fields($token))->assertOk()->assertViewHas('token', self::DELETE_TOKEN);
        $requests = $this->coreRequests('POST /pastes');
        $this->assertCount(2, $requests);
        $this->assertSame($this->coreBody($requests[0])['idempotency_key'], $this->coreBody($requests[1])['idempotency_key']);

        $later = $this->post('/new', self::fields($token))->assertStatus(303)->assertRedirect('/p/Dup000000001/token');
        $this->assertStringNotContainsString(self::DELETE_TOKEN, (string) $later->getContent());
        $this->assertCount(2, $this->coreRequests('POST /pastes'));
    }

    public function test_a_duplicate_submission_by_a_user_goes_to_the_paste_without_calling_core(): void
    {
        $this->withoutMiddleware(EnsureSessionIsValid::class);
        $this->actingAs(self::user());
        $token = $this->formToken();
        $this->setRedis($token, 'paste:Dup000000002');
        $this->post('/new', self::fields($token))->assertStatus(303)->assertRedirect('/p/Dup000000002');
        $this->assertSame([], $this->coreRequests('POST /pastes'));
    }

    public function test_a_submission_still_pending_waits_three_seconds_then_asks_to_wait(): void
    {
        $token = $this->formToken();
        $this->setRedis($token, 'pending');
        $response = $this->post('/new', self::fields($token))->assertStatus(409);
        $this->assertSame(['form_token' => ['submission_pending']], $response->viewData('fieldErrors'));
        $this->assertSame(MaskedTokens::unmask($token), $response->viewData('formToken'));
        Sleep::assertSleptTimes(FormTokens::WAIT_ROUNDS);
        $this->assertSame([], $this->coreRequests('POST /pastes'));
    }

    public function test_a_pending_submission_that_finishes_while_waiting_is_followed(): void
    {
        $this->withoutMiddleware(EnsureSessionIsValid::class);
        $this->actingAs(self::user());
        $token = $this->formToken();
        $key = $this->replayKey($token);
        Redis::connection()->command('set', [$key, 'pending', 'EX', 60]);
        $rounds = 0;
        Sleep::whenFakingSleep(static function () use (&$rounds, $key): void {
            $rounds++;
            if ($rounds === 3) {
                Redis::connection()->command('set', [$key, 'paste:Late00000001', 'EX', 60]);
            }
        });
        $this->post('/new', self::fields($token))->assertRedirect('/p/Late00000001');
        $this->assertSame(3, $rounds);
    }

    public function test_core_rejections_void_the_token_and_issue_a_new_one(): void
    {
        $this->core('POST /pastes', self::coreError(422, 'validation_failed', ['fields' => ['title' => ['too_long']]]));
        $token = $this->formToken();
        $response = $this->post('/new', self::fields($token))->assertStatus(422);
        $this->assertSame('void', $this->redisValue($token));
        $this->assertNotSame(MaskedTokens::unmask($token), $response->viewData('formToken'));
        $this->post('/new', self::fields($token))->assertStatus(422)->assertViewHas('fieldErrors', ['form_token' => ['form_expired']]);
        $this->assertCount(1, $this->coreRequests('POST /pastes'));
    }

    public function test_an_unreachable_core_keeps_the_token_so_a_retry_replays_the_same_key(): void
    {
        $this->core('POST /pastes', Http::failedConnection());
        $token = $this->formToken();
        $response = $this->post('/new', self::fields($token))->assertStatus(503)->assertHeader('Retry-After', '30');
        $this->assertSame(MaskedTokens::unmask($token), $response->viewData('formToken'));
        $this->assertNull($this->redisValue($token));

        $this->created('Ret000000001');
        $this->post('/new', self::fields($token))->assertOk()->assertViewHas('id', 'Ret000000001');
        $keys = array_map(fn (Request $request): mixed => $this->coreBody($request)['idempotency_key'], $this->coreRequests('POST /pastes'));
        $raw = (string) MaskedTokens::unmask($token);
        $this->assertSame([FormTokens::idempotencyKey($raw), FormTokens::idempotencyKey($raw)], $keys);
    }

    public function test_core_still_holding_the_idempotency_lock_asks_to_wait_with_the_same_token(): void
    {
        $this->core('POST /pastes', self::coreError(409, 'idempotency_in_progress'));
        $token = $this->formToken();
        $response = $this->post('/new', self::fields($token))->assertStatus(409)->assertHeader('Retry-After', '1');
        $this->assertSame(MaskedTokens::unmask($token), $response->viewData('formToken'));
        $this->assertNull($this->redisValue($token));
    }

    public function test_local_validation_voids_the_token(): void
    {
        $token = $this->formToken();
        $response = $this->post('/new', self::fields($token, ['content' => '']))->assertStatus(422);
        $this->assertNotSame(MaskedTokens::unmask($token), $response->viewData('formToken'));
        $this->assertSame('void', $this->redisValue($token));
        $this->post('/new', self::fields($token))->assertStatus(422)->assertViewHas('fieldErrors', ['form_token' => ['form_expired']]);
        $this->assertSame([], $this->coreRequests('POST /pastes'));
    }

    public function test_idempotency_keys_are_bound_to_the_token_and_the_app_key(): void
    {
        $token = str_repeat('A', 43);
        $key = FormTokens::idempotencyKey($token);
        $this->assertMatchesRegularExpression('/\A[A-Za-z0-9_-]{43}\z/', $key);
        $this->assertSame($key, FormTokens::idempotencyKey($token));
        $this->assertNotSame($key, FormTokens::idempotencyKey(str_repeat('B', 43)));
        config(['app.key' => 'base64:'.base64_encode(str_repeat("\x01", 32))]);
        $this->assertNotSame($key, FormTokens::idempotencyKey($token));
    }

    public function test_comment_tokens_stop_double_posts(): void
    {
        $this->withoutMiddleware(EnsureSessionIsValid::class);
        $this->actingAs(self::user());
        $this->core('POST /pastes/'.self::ID.'/comments', Http::response(['comment' => self::comment()], 201));
        $token = $this->formToken('comment');
        $this->post('/p/'.self::ID.'/comments', ['form_token' => $token, 'body' => 'first'])
            ->assertRedirect('/p/'.self::ID.'#c-0199a2b4-0000-7000-8000-00000000c001')->assertSessionHas('notice.type', 'ok');
        $this->assertSame('comment:0199a2b4-0000-7000-8000-00000000c001', $this->redisValue($token, 'comment'));

        $this->post('/p/'.self::ID.'/comments', ['form_token' => $token, 'body' => 'first'])
            ->assertRedirect('/p/'.self::ID.'#c-0199a2b4-0000-7000-8000-00000000c001')->assertSessionHas('notice.type', 'info')->assertSessionHas('notice.text', $this->lang('validation.forms.comment_already_posted'));

        $pending = $this->formToken('comment');
        $this->setRedis($pending, 'pending', 'comment');
        $this->post('/p/'.self::ID.'/comments', ['form_token' => $pending, 'body' => 'first'])
            ->assertRedirect('/p/'.self::ID.'#comments')->assertSessionHas('notice.text', $this->lang('validation.forms.comment_already_posted'));
        $this->assertCount(1, $this->coreRequests('POST /pastes/'.self::ID.'/comments'));

        $this->post('/p/'.self::ID.'/comments', ['form_token' => $this->formToken('paste'), 'body' => 'x'])
            ->assertSessionHasErrors(['body' => $this->lang('validation.codes.form_expired')])
            ->assertSessionHas('comment_draft', 'x');
        $this->assertCount(1, $this->coreRequests('POST /pastes/'.self::ID.'/comments'));
    }

    public function test_the_paste_page_issues_a_comment_token_only_where_the_viewer_can_comment(): void
    {
        $this->withoutMiddleware(EnsureSessionIsValid::class);
        $view = static fn (bool $canComment): array => [
            'paste' => self::paste(['comment_count' => 1]),
            'viewer' => self::viewer(['can_comment' => $canComment]),
            'content' => self::highlighted([[['tx', 'x']]]),
        ];
        $this->core('GET /pastes/'.self::ID.'/comments', Http::response(['items' => [self::comment()], 'next' => null]));
        $this->core('GET /pastes/'.self::ID.'/view', Http::response($view(true)));
        $token = $this->actingAs(self::user())->get('/p/'.self::ID)->assertOk()->viewData('commentFormToken');
        $this->assertIsString($token);
        $this->assertMatchesRegularExpression(FormTokens::TOKEN, $token);

        $this->core('GET /pastes/'.self::ID.'/view', Http::response($view(false)));
        $this->assertNull($this->get('/p/'.self::ID)->viewData('commentFormToken'));
    }

    public function test_claims_reject_results_recorded_for_another_form_or_malformed(): void
    {
        foreach (['comment:0199a2b4-0000-7000-8000-00000000c001', 'paste:../../etc', 'paste:', 'done', 'void'] as $value) {
            $token = $this->formToken();
            $this->setRedis($token, $value);
            $response = $this->post('/new', self::fields($token))->assertStatus(422);
            $this->assertSame(['form_token' => ['form_expired']], $response->viewData('fieldErrors'), $value);
        }
        $this->assertSame([], $this->coreRequests('POST /pastes'));
    }
}
