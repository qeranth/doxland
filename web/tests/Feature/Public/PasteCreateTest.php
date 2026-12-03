<?php

declare(strict_types=1);

namespace Tests\Feature\Public;

use App\Auth\Middleware\EnsureSessionIsValid;
use App\Support\Http\Secrets;
use Illuminate\Support\Facades\Http;
use Tests\Feature\Public\Concerns\FakesCore;
use Tests\Support\ReadsViews;
use Tests\TestCase;

final class PasteCreateTest extends TestCase
{
    use FakesCore;
    use ReadsViews;

    private const TOKEN = 'dlt_AbCdEfGhIjKlMnOpQrStUvWxYz0123456789-_abcde';

    /**
     * @param  array<string, string>  $overrides
     * @return array<string, string>
     */
    private function form(array $overrides = []): array
    {
        return array_merge([
            'form_token' => $this->formToken(),
            'title' => 'hello',
            'content' => "print(1)\n",
            'syntax' => 'python',
            'expiry' => '1d',
            'visibility' => 'public',
            'comments_enabled' => '1',
            'encrypted' => '0',
            'pow_challenge' => '',
            'pow_nonce' => '',
        ], $overrides);
    }

    public function test_a_missing_or_unknown_visibility_is_refused_and_never_read_as_public(): void
    {
        $form = $this->form();
        unset($form['visibility']);
        $missing = $this->post('/new', $form)->assertStatus(422);
        $this->assertSame(['unknown_visibility'], $this->fieldError($missing, 'visibility'));
        $this->assertSame('unlisted', $missing->viewData('who'));
        $unknown = $this->post('/new', $this->form(['visibility' => 'everyone']))->assertStatus(422);
        $this->assertSame(['unknown_visibility'], $this->fieldError($unknown, 'visibility'));
        $this->assertSame('unlisted', $unknown->viewData('who'));
        $this->assertSame([], $this->coreRequests('POST /pastes'));
        $this->assertSame('public', $this->get('/new')->assertOk()->viewData('who'));
    }

    public function test_guest_form_offers_pow_and_no_private_option(): void
    {
        $response = $this->get('/new');
        $response->assertOk();
        $html = (string) $response->getContent();
        $this->assertStringContainsString('data-pow-scope="paste"', $html);
        $this->assertStringContainsString('data-pow-challenge="v1.paste.18.1793427200.AQIDBAUGBwgJCgsMDQ4PEA.'.str_repeat('A', 43).'"', $html);
        $this->assertStringContainsString('<input type="hidden" name="pow_challenge" value="">', $html);
        $this->assertStringContainsString('<input type="hidden" name="pow_nonce" value="">', $html);
        $this->assertStringContainsString('data-pow-status', $html);
        $this->assertStringContainsString('<input type="hidden" name="encrypted" value="0">', $html);
        $this->assertStringContainsString('data-e2e', $html);
        $this->assertFalse($response->viewData('canPrivate'));
        $this->assertSame(['public', 'unlisted'], $response->viewData('visibilities'));
        $this->assertSame('public', $response->viewData('who'));
        $this->assertSame('auto', $this->viewArray($response, 'values')['syntax']);
        $this->assertSame('auto', array_key_first($this->viewArray($response, 'syntaxes')));
        $this->assertStringContainsString('name="comments_enabled" value="1" checked', $html);
        $this->assertStringContainsString('name="_token"', $html);
        [$pow] = $this->coreRequests('POST /pow/challenge');
        $this->assertSame(['scope' => 'paste'], $this->coreBody($pow));
    }

    public function test_guest_create_without_javascript_sends_null_pow_and_shows_the_token_once(): void
    {
        $this->core('POST /pastes', Http::response(['paste' => self::paste(['id' => 'New000000001', 'owner_id' => null, 'owner_name' => null]), 'delete_token' => self::TOKEN], 201));
        $response = $this->post('/new', $this->form(['content' => "  keep\r\nexact\t \r\n\r\n", 'title' => '  spaced title  ']));
        $response->assertOk()->assertViewIs('paste.token')->assertViewHas('token', self::TOKEN)->assertViewHas('protected', false)->assertSee(self::TOKEN);
        $response->assertHeader(Secrets::HEADER, 'no')->assertHeader('Cache-Control', 'no-store, private');
        $this->assertSame([], $response->headers->getCookies());
        $this->assertFalse($response->headers->has('ETag'));

        [$request] = $this->coreRequests('POST /pastes');
        $body = $this->coreBody($request);
        $this->assertSame("  keep\nexact\t \n\n", $body['content']);
        $this->assertSame([
            'title', 'content', 'syntax', 'display', 'expiry', 'visibility', 'burn_after_read', 'encrypted', 'vault_entry', 'comments_enabled', 'pow', 'idempotency_key',
            'max_views', 'fork_of', 'e2e',
        ], array_keys($body));
        $this->assertNull($body['max_views']);
        $this->assertNull($body['fork_of']);
        $this->assertNull($body['e2e']);
        $this->assertIsString($body['idempotency_key']);
        $this->assertMatchesRegularExpression('/\A[A-Za-z0-9_-]{43}\z/', $body['idempotency_key']);
        $this->assertNull($body['pow']);
        $this->assertArrayNotHasKey('password', $body);
        $this->assertNull($body['vault_entry']);
        $this->assertFalse($body['encrypted']);
        $this->assertTrue($body['comments_enabled']);
        $this->assertSame('anon', $request->header('X-Doxland-Actor')[0]);

        $this->core('GET /pastes/New000000001/meta', Http::response(['paste' => self::paste(['id' => 'New000000001', 'owner_id' => null, 'owner_name' => null]), 'viewer' => ['is_owner' => false]]));
        $this->get('/p/New000000001/token')->assertOk()->assertDontSee(self::TOKEN)->assertViewHas('token', null)->assertHeader(Secrets::HEADER, 'no');
    }

    public function test_malformed_delete_token_from_core_fails_closed(): void
    {
        $this->core('POST /pastes', Http::response(['paste' => self::paste(['owner_id' => null, 'owner_name' => null]), 'delete_token' => 'dlt_short'], 201));
        $this->post('/new', $this->form())->assertStatus(503)->assertSessionMissing('delete_token');
    }

    public function test_token_flash_only_shows_for_its_own_paste(): void
    {
        $this->withGuestSession(['delete_token' => ['paste_id' => 'Other0000001', 'token' => self::TOKEN]])
            ->get('/p/New000000001/token')->assertOk()->assertDontSee(self::TOKEN);
        $this->withGuestSession(['delete_token' => ['paste_id' => 'New000000001', 'token' => self::TOKEN]])
            ->get('/p/New000000001/token')->assertOk()->assertSee(self::TOKEN)->assertHeader(Secrets::HEADER, 'no');
    }

    public function test_valid_pow_is_forwarded_and_malformed_pow_is_refused(): void
    {
        $challenge = 'v1.paste.18.1793427200.AQIDBAUGBwgJCgsMDQ4PEA.'.str_repeat('Q', 43);
        $this->core('POST /pastes', Http::response(['paste' => self::paste(['owner_id' => null, 'owner_name' => null]), 'delete_token' => self::TOKEN], 201));
        $this->post('/new', $this->form(['pow_challenge' => $challenge, 'pow_nonce' => '11376']))->assertOk()->assertViewIs('paste.token');
        [$request] = $this->coreRequests('POST /pastes');
        $this->assertSame(['challenge' => $challenge, 'nonce' => '11376'], $this->coreBody($request)['pow']);

        $this->post('/new', $this->form(['pow_challenge' => $challenge, 'pow_nonce' => 'abc']))->assertStatus(422)->assertViewHas('fieldErrors', static fn (array $errors): bool => ($errors['_form'] ?? []) === ['pow_invalid']);
        $this->post('/new', $this->form(['pow_challenge' => 'v1.report.18.1793427200.AQIDBAUGBwgJCgsMDQ4PEA.'.str_repeat('Q', 43), 'pow_nonce' => '1']))->assertStatus(422);
        $this->assertCount(1, $this->coreRequests('POST /pastes'));
    }

    public function test_local_validation_re_renders_with_422_and_keeps_input_but_never_the_password(): void
    {
        $cases = [
            ['content' => ''],
            ['title' => str_repeat('t', 121)],
            ['syntax' => 'cobol'],
            ['expiry' => 'forever'],
            ['visibility' => 'private'],
            ['visibility' => 'secret'],
            ['password' => '12345'],
            ['password' => str_repeat('p', 129)],
            ['content' => "nul\0byte"],
            ['content' => "bad\xffutf8"],
            ['encrypted' => '1', 'syntax' => 'python'],
        ];
        foreach ($cases as $override) {
            $response = $this->post('/new', $this->form($override + ['title' => 'kept <title>']));
            $response->assertStatus(422);
            $response->assertViewHas('fieldErrors');
            $response->assertHeader('Cache-Control', 'no-store, private');
            $this->assertStringNotContainsString('12345', (string) $response->getContent());
        }
        $this->post('/new', $this->form(['title' => 'kept <title>', 'content' => '']))->assertSee('value="kept &lt;title&gt;"', false);
        $this->post('/new', $this->form(['content' => str_repeat('x', 2_097_153)]))->assertStatus(422)->assertViewHas('fieldErrors', static fn (array $errors): bool => ($errors['content'] ?? []) === ['too_long']);
        $this->assertSame([], $this->coreRequests('POST /pastes'));
    }

    public function test_content_round_trips_into_the_textarea_exactly(): void
    {
        $response = $this->post('/new', $this->form(['syntax' => 'cobol', 'content' => "\n\nleading newlines </textarea><script>x</script>"]));
        $html = (string) $response->getContent();
        $this->assertSame("\n\nleading newlines </textarea><script>x</script>", $this->viewArray($response, 'values')['content']);
        $this->assertStringContainsString("\n\n\nleading newlines &lt;/textarea&gt;&lt;script&gt;x&lt;/script&gt;</textarea>", $html);
        $this->assertStringNotContainsString('<script>x</script>', $html);
    }

    public function test_core_errors_are_mapped_to_form_states(): void
    {
        $this->core('POST /pastes', self::coreError(422, 'validation_failed', ['fields' => ['title' => ['too_long'], 'mystery' => ['invalid']]]));
        $this->post('/new', $this->form())->assertStatus(422)->assertViewHas('fieldErrors', static fn (array $errors): bool => isset($errors['title']));

        $this->core('POST /pastes', self::coreError(422, 'pow_invalid'));
        $this->post('/new', $this->form())->assertStatus(422)->assertViewHas('fieldErrors', static fn (array $errors): bool => ($errors['_form'] ?? []) === ['pow_invalid']);

        $this->core('POST /pastes', self::coreError(429, 'rate_limited', ['retry_after' => 180]));
        $this->post('/new', $this->form(['content' => 'my precious text']))
            ->assertStatus(429)->assertHeader('Retry-After', '180')->assertViewHas('retryAfter', 180)->assertSee('my precious text');

        $this->core('POST /pastes', self::coreError(451, 'blocked_content'));
        $this->post('/new', $this->form())->assertStatus(451)->assertViewHas('fieldErrors', static fn (array $errors): bool => ($errors['_form'] ?? []) === ['blocked_content']);

        $this->core('POST /pastes', self::coreError(403, 'banned'));
        $this->post('/new', $this->form())->assertStatus(403)->assertViewHas('fieldErrors', static fn (array $errors): bool => ($errors['_form'] ?? []) === ['banned']);

        $this->core('POST /pastes', self::coreError(413, 'payload_too_large'));
        $this->post('/new', $this->form())->assertStatus(413);

        $this->core('POST /pastes', Http::failedConnection());
        $this->post('/new', $this->form(['content' => 'survives outages']))->assertStatus(503)->assertSee('survives outages')->assertViewHas('fieldErrors', static fn (array $errors): bool => ($errors['_form'] ?? []) === ['unavailable']);
    }

    public function test_signed_in_users_without_a_paid_rank_solve_the_proof_of_work(): void
    {
        $this->withoutMiddleware(EnsureSessionIsValid::class);
        $user = self::user();
        $this->actingAs($user)->get('/new')->assertOk()->assertSee('value="private"', false)->assertSee('data-pow-scope="paste"', false)
            ->assertSee('data-content-max="1048576"', false);
        $this->assertCount(1, $this->coreRequests('POST /pow/challenge'));
        $this->actingAs($user)
            ->post('/new', $this->form(['visibility' => 'private', 'pow_challenge' => 'junk', 'pow_nonce' => 'junk']))
            ->assertStatus(422);
        $this->assertSame([], $this->coreRequests('POST /pastes'));

        $this->core('POST /pastes', Http::response(['paste' => self::paste(self::protectedPaste(['id' => 'Own000000002', 'visibility' => 'private'])), 'delete_token' => null], 201));
        $this->actingAs($user)->post('/new', $this->form(['visibility' => 'private'] + self::envelopeFields()))->assertStatus(303)->assertRedirect('/p/Own000000002/token');
        [$request] = $this->coreRequests('POST /pastes');
        $this->assertNull($this->coreBody($request)['pow']);
    }

    public function test_the_ready_page_reminds_the_author_that_readers_also_need_the_password(): void
    {
        $hint = $this->lang('public.new.password_hint');
        foreach (['key_passphrase' => true, 'key' => false] as $mode => $shown) {
            $id = $shown ? 'Pwd000000001' : 'Key000000001';
            $this->core('POST /pastes', Http::response(['paste' => self::paste(self::protectedPaste(['id' => $id, 'visibility' => 'unlisted', 'e2e' => ['v' => 2, 'id' => str_repeat('A', 43), 'mode' => $mode]])), 'delete_token' => self::TOKEN], 201));
            $page = $this->post('/new', $this->form(['visibility' => 'unlisted'] + self::envelopeFields()))->assertOk()->assertViewIs('paste.token')->assertViewHas('id', $id);
            $shown ? $page->assertSee($hint) : $page->assertDontSee($hint);
        }
        $this->core('GET /pastes/Pwd000000002/meta', Http::response(['paste' => self::paste(self::protectedPaste(['id' => 'Pwd000000002', 'visibility' => 'unlisted', 'e2e' => ['v' => 2, 'id' => str_repeat('A', 43), 'mode' => 'key_passphrase']])), 'viewer' => ['is_owner' => false]]));
        $this->get('/p/Pwd000000002/token')->assertOk()->assertSee($hint);
    }

    public function test_paid_ranks_post_without_pow_and_land_on_the_paste(): void
    {
        $this->withoutMiddleware(EnsureSessionIsValid::class);
        $this->useRank('rich');
        $this->core('POST /pastes', Http::response(['paste' => self::paste(self::protectedPaste(['id' => 'Own000000001', 'visibility' => 'private', 'burn_after_read' => true, 'comments_enabled' => false])), 'delete_token' => null], 201));
        $user = self::user();
        $this->actingAs($user)->get('/new')->assertOk()->assertSee('value="private"', false)->assertDontSee('data-pow-scope', false)
            ->assertSee('data-content-max="1572864"', false)->assertSee('value="never"', false);
        $this->assertSame([], $this->coreRequests('POST /pow/challenge'));

        $this->actingAs($user)
            ->post('/new', $this->form(['visibility' => 'private', 'pow_challenge' => 'junk', 'pow_nonce' => 'junk', 'burn_after_read' => '1'] + self::envelopeFields()))
            ->assertStatus(303)->assertRedirect('/p/Own000000001/token');
        [$request] = $this->coreRequests('POST /pastes');
        $body = $this->coreBody($request);
        $this->assertNull($body['pow']);
        $this->assertTrue($body['burn_after_read']);
        $this->assertFalse($body['comments_enabled']);
        $this->assertSame('user:0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b:user', $request->header('X-Doxland-Actor')[0]);
        $this->assertSame('alice_01', $request->header('X-Doxland-Actor-Name')[0]);
    }

    public function test_encrypted_submission_is_forwarded_and_restorable_on_error(): void
    {
        $envelope = str_repeat('RFhFMgIBAA', 60);
        $this->core('POST /pastes', self::coreError(429, 'rate_limited', ['retry_after' => 5]));
        $response = $this->post('/new', $this->form(['syntax' => 'auto', 'encrypted' => '1', 'title' => '', 'content' => $envelope, 'visibility' => 'unlisted']));
        $response->assertStatus(429);
        $this->assertSame($envelope, $this->viewArray($response, 'values')['content']);
        [$request] = $this->coreRequests('POST /pastes');
        $body = $this->coreBody($request);
        $this->assertTrue($body['encrypted']);
        $this->assertSame('text', $body['syntax']);
        $this->assertSame('auto', $body['display']);
        $this->assertNull($body['e2e']);
        $this->assertStringContainsString("'wasm-unsafe-eval'", (string) $response->headers->get('Content-Security-Policy'));
    }

    public function test_encrypted_submissions_refuse_v1_envelopes_and_plaintext_titles(): void
    {
        $response = $this->post('/new', $this->form(['encrypted' => '1', 'syntax' => 'text', 'title' => 'leaks', 'content' => '{"v":1,"ct":"x"}']));
        $response->assertStatus(422);
        $this->assertSame(['encrypted_title_sealed'], $this->fieldError($response, 'title'));
        $this->assertSame(['invalid_envelope'], $this->fieldError($response, 'content'));
        $this->assertSame([], $this->coreRequests('POST /pastes'));
    }

    public function test_protected_pastes_must_arrive_encrypted_and_public_ones_must_not(): void
    {
        $this->withoutMiddleware(EnsureSessionIsValid::class);
        $user = self::user();
        foreach ([['visibility' => 'unlisted'], ['burn_after_read' => '1'], ['max_views' => '3']] as $fields) {
            $response = $this->post('/new', $this->form($fields))->assertStatus(422);
            $this->assertSame(['e2e_required'], $this->fieldError($response, 'content'), (string) json_encode($fields));
        }
        $entry = str_repeat('A', 842);
        $this->post('/new', $this->form(self::envelopeFields() + ['visibility' => 'unlisted', 'vault_entry' => $entry]))->assertStatus(422);
        $private = $this->actingAs($user)->post('/new', $this->form(['visibility' => 'private']))->assertStatus(422);
        $this->assertSame(['e2e_required'], $this->fieldError($private, 'content'));
        $password = $this->post('/new', $this->form(['password' => 'hunter22'] + self::envelopeFields() + ['visibility' => 'unlisted']))->assertStatus(422);
        $this->assertSame(['e2e_required'], $this->fieldError($password, 'password'));
        $this->assertStringNotContainsString('hunter22', (string) $password->getContent());
        $public = $this->post('/new', $this->form(self::envelopeFields() + ['visibility' => 'public']))->assertStatus(422);
        $this->assertSame(['e2e_not_public'], $this->fieldError($public, 'visibility'));

        $this->actingAs($user)->post('/new', $this->form(self::envelopeFields() + ['visibility' => 'unlisted', 'vault_entry' => $entry.'A']))->assertStatus(422);
        $this->actingAs($user)->post('/new', $this->form(['visibility' => 'public', 'vault_entry' => $entry]))->assertStatus(422);
        $this->assertSame([], $this->coreRequests('POST /pastes'));

        $this->core('POST /pastes', Http::response(['paste' => self::paste(self::protectedPaste(['id' => 'Own000000003', 'visibility' => 'unlisted'])), 'delete_token' => null], 201));
        $this->actingAs($user)->post('/new', $this->form(self::envelopeFields() + ['visibility' => 'unlisted', 'vault_entry' => $entry]))
            ->assertStatus(303)->assertRedirect('/p/Own000000003/token');
        [$request] = $this->coreRequests('POST /pastes');
        $body = $this->coreBody($request);
        $this->assertSame($entry, $body['vault_entry']);
        $this->assertTrue($body['encrypted']);
        $this->assertSame('unlisted', $body['visibility']);

        $this->core('POST /pastes', Http::response(['paste' => self::paste(['id' => 'Own000000004', 'visibility' => 'unlisted']), 'delete_token' => null], 201));
        $this->actingAs($user)->post('/new', $this->form(self::envelopeFields() + ['visibility' => 'unlisted']))->assertStatus(503);
    }

    public function test_view_limits_are_validated_and_turn_comments_off(): void
    {
        $this->post('/new', $this->form(['max_views' => '0']))->assertStatus(422);
        $this->post('/new', $this->form(['max_views' => '1001']))->assertStatus(422);
        $this->post('/new', $this->form(['max_views' => '5', 'burn_after_read' => '1']))->assertStatus(422)->assertViewHas('fieldErrors', static fn (array $errors): bool => ($errors['max_views'] ?? []) === ['conflicts_burn']);
        $this->assertSame([], $this->coreRequests('POST /pastes'));

        $this->core('POST /pastes', Http::response(['paste' => self::paste(self::protectedPaste(['id' => 'New000000001', 'visibility' => 'unlisted', 'max_views' => 5, 'views_left' => 5, 'comments_enabled' => false])), 'delete_token' => self::TOKEN], 201));
        $this->post('/new', $this->form(['max_views' => '5', 'visibility' => 'unlisted'] + self::envelopeFields()))->assertOk()->assertViewIs('paste.token');
        [$request] = $this->coreRequests('POST /pastes');
        $body = $this->coreBody($request);
        $this->assertSame(5, $body['max_views']);
        $this->assertFalse($body['comments_enabled']);
    }

    public function test_fork_draft_prefills_the_form_and_sends_fork_of_without_an_unlock_token(): void
    {
        $this->withoutMiddleware(EnsureSessionIsValid::class);
        $draft = ['fork_of' => 'Src000000001', 'fork_rev' => 2, 'title' => 'copied <x>', 'syntax' => 'rust', 'content' => "fn main() {}\n", 'visibility' => 'unlisted', 'envelope' => null, 'encrypted' => false];
        $response = $this->actingAs(self::user())->withSession(['fork_draft' => $draft])->get('/new')->assertOk();
        $this->assertSame('copied <x>', $this->viewArray($response, 'values')['title']);
        $this->assertSame('code', $this->viewArray($response, 'values')['display']);
        $this->assertSame('rust', $this->viewArray($response, 'values')['syntax']);
        $this->assertSame(['id' => 'Src000000001', 'revision' => 2, 'rev' => 2, 'encrypted' => false], $response->viewData('fork'));
        $this->assertNull($response->viewData('forkEnvelope'));

        $this->core('POST /pastes', Http::response(['paste' => self::paste(['id' => 'New000000001', 'forked_from' => ['paste_id' => 'Src000000001', 'revision' => 2]]), 'delete_token' => self::TOKEN], 201));
        $this->post('/new', $this->form(['fork_of' => 'Src000000001', 'fork_rev' => '2']))->assertStatus(303);
        [$request] = $this->coreRequests('POST /pastes');
        $this->assertSame(['paste_id' => 'Src000000001', 'revision' => 2, 'unlock_token' => null], $this->coreBody($request)['fork_of']);

        $this->post('/new', $this->form(['fork_of' => 'Src000000001', 'fork_rev' => '0']))->assertStatus(422);
        $this->post('/new', $this->form(['fork_of' => '../etc', 'fork_rev' => '2']))->assertStatus(422);
        $this->assertCount(1, $this->coreRequests('POST /pastes'));
    }

    public function test_tampered_fork_drafts_are_ignored(): void
    {
        foreach ([
            ['fork_of' => 'Src000000001', 'fork_rev' => 2, 'title' => 't', 'syntax' => 'rust', 'content' => 'x', 'visibility' => 'everyone', 'envelope' => null, 'encrypted' => false],
            ['fork_of' => 'Src000000001', 'fork_rev' => 101, 'title' => 't', 'syntax' => 'rust', 'content' => 'x', 'visibility' => 'public', 'envelope' => null, 'encrypted' => false],
            ['fork_of' => 'Src000000001', 'fork_rev' => 2, 'title' => 't', 'syntax' => 'rust', 'content' => 'x', 'visibility' => 'public', 'envelope' => null, 'encrypted' => true],
            'not-an-array',
        ] as $draft) {
            $response = $this->withSession(['fork_draft' => $draft])->get('/new')->assertOk();
            $this->assertNull($response->viewData('fork'));
            $this->assertSame('', $this->viewArray($response, 'values')['content']);
        }
    }

    public function test_fork_refusals_from_core_re_render_the_form(): void
    {
        $this->core('POST /pastes', self::coreError(422, 'invalid', ['fields' => ['visibility' => ['fork_visibility_wider']]]));
        $response = $this->post('/new', $this->form(['fork_of' => 'Src000000001', 'fork_rev' => '1']))->assertStatus(422);
        $this->assertSame(['fork_visibility_wider'], $this->fieldError($response, 'visibility'));
        $this->core('POST /pastes', self::coreError(404, 'not_found'));
        $this->assertSame(['fork_source_unavailable'], $this->fieldError($this->post('/new', $this->form(['fork_of' => 'Src000000001', 'fork_rev' => '1']))->assertStatus(409), '_form'));
    }

    public function test_the_form_offers_the_displays_with_auto_first(): void
    {
        $response = $this->get('/new')->assertOk();
        $this->assertSame('auto', $this->viewArray($response, 'values')['display']);
        $this->assertSame(['auto', 'text', 'code'], $response->viewData('displays'));
    }

    public function test_display_and_syntax_reach_core_as_the_spec_combines_them(): void
    {
        $this->core('POST /pastes', Http::response(['paste' => self::paste(['id' => 'New000000001', 'owner_id' => null, 'owner_name' => null]), 'delete_token' => self::TOKEN], 201));
        $cases = [
            [['display' => 'auto', 'syntax' => 'auto'], 'auto', 'auto'],
            [['display' => 'auto', 'syntax' => 'text'], 'auto', 'auto'],
            [['display' => 'text', 'syntax' => 'text'], 'text', 'text'],
            [['display' => 'text', 'syntax' => 'auto'], 'text', 'text'],
            [['display' => 'code', 'syntax' => 'python'], 'code', 'python'],
            [['display' => 'code', 'syntax' => 'text'], 'code', 'text'],
            [['display' => 'code', 'syntax' => 'auto'], 'code', 'auto'],
            [['syntax' => 'rust'], 'code', 'rust'],
            [['syntax' => 'text'], 'auto', 'auto'],
            [['syntax' => 'auto'], 'auto', 'auto'],
            [['display' => 'auto', 'syntax' => 'auto', 'encrypted' => '1', 'title' => '', 'content' => str_repeat('RFhFMgIBAA', 4), 'visibility' => 'unlisted'], 'auto', 'text'],
        ];
        foreach ($cases as $index => [$fields, $display, $syntax]) {
            if (($fields['encrypted'] ?? '0') === '1') {
                $this->core('POST /pastes', Http::response(['paste' => self::paste(self::protectedPaste(['id' => 'New000000001', 'visibility' => 'unlisted', 'owner_id' => null, 'owner_name' => null])), 'delete_token' => self::TOKEN], 201));
            }
            $this->post('/new', $this->form($fields))->assertOk()->assertViewIs('paste.token');
            $requests = $this->coreRequests('POST /pastes');
            $body = $this->coreBody($requests[$index]);
            $this->assertSame([$display, $syntax], [$body['display'], $body['syntax']], json_encode($fields) ?: '');
        }
    }

    public function test_display_combinations_are_validated_before_core_sees_them(): void
    {
        $cases = [
            [['display' => 'auto', 'syntax' => 'python'], 'syntax', 'conflicts_display'],
            [['display' => 'text', 'syntax' => 'rust'], 'syntax', 'conflicts_display'],
            [['display' => 'html', 'syntax' => 'auto'], 'display', 'unknown_display'],
            [['display' => 'AUTO', 'syntax' => 'auto'], 'display', 'unknown_display'],
            [['display' => 'code', 'syntax' => 'auto', 'encrypted' => '1', 'title' => '', 'content' => 'RFhFMgIBAA'], 'display', 'encrypted_requires_auto'],
            [['display' => 'text', 'syntax' => 'text', 'encrypted' => '1', 'title' => '', 'content' => 'RFhFMgIBAA'], 'display', 'encrypted_requires_auto'],
            [['display' => 'auto', 'syntax' => 'cobol'], 'syntax', 'unknown_syntax'],
        ];
        foreach ($cases as [$fields, $field, $code]) {
            $response = $this->post('/new', $this->form($fields))->assertStatus(422);
            $this->assertSame([$code], $this->fieldError($response, $field), json_encode($fields) ?: '');
        }
        $this->post('/new', array_merge($this->form(), ['display' => ['code']]))->assertStatus(400);
        $this->assertSame([], $this->coreRequests('POST /pastes'));
    }

    public function test_display_field_codes_from_core_land_on_their_fields(): void
    {
        $this->core('POST /pastes', self::coreError(422, 'validation_failed', ['fields' => ['display' => ['unknown_display'], 'syntax' => ['conflicts_display']]]));
        $response = $this->post('/new', $this->form(['display' => 'code']))->assertStatus(422);
        $this->assertSame(['unknown_display'], $this->fieldError($response, 'display'));
        $this->assertSame(['conflicts_display'], $this->fieldError($response, 'syntax'));
    }

    public function test_a_core_error_on_a_field_the_form_does_not_show_is_still_announced(): void
    {
        $this->core('POST /pastes', self::coreError(422, 'validation_failed', ['fields' => ['password' => ['required']]]));
        $this->post('/new', $this->form(['content' => 'kept text']))
            ->assertStatus(422)
            ->assertSee('[!] '.__('public.new.errors.invalid'), false)
            ->assertSee('kept text');
    }

    public function test_fork_drafts_carry_their_display_and_fall_back_to_auto(): void
    {
        $draft = static fn (array $extra): array => $extra + ['fork_of' => 'Src000000001', 'fork_rev' => 1, 'title' => 't', 'syntax' => 'text', 'content' => 'x', 'visibility' => 'public', 'envelope' => null, 'encrypted' => false];
        foreach ([
            [['display' => 'text'], 'text', 'text'],
            [['display' => 'auto', 'syntax' => 'python'], 'auto', 'auto'],
            [['display' => 'code', 'syntax' => 'python'], 'code', 'python'],
            [['display' => 'person'], 'auto', 'auto'],
            [['display' => ['code']], 'auto', 'auto'],
        ] as [$extra, $display, $syntax]) {
            $values = $this->viewArray($this->withGuestSession(['fork_draft' => $draft($extra)])->get('/new')->assertOk(), 'values');
            $this->assertSame([$display, $syntax], [$values['display'], $values['syntax']], json_encode($extra) ?: '');
        }
        $encrypted = $draft(['display' => 'code', 'encrypted' => true, 'envelope' => 'RFhFMgIBAA', 'content' => '']);
        $values = $this->viewArray($this->withGuestSession(['fork_draft' => $encrypted])->get('/new')->assertOk(), 'values');
        $this->assertSame(['auto', 'text'], [$values['display'], $values['syntax']]);
    }

    /** @return array<string, string> */
    private static function envelopeFields(): array
    {
        return ['encrypted' => '1', 'title' => '', 'syntax' => 'text', 'display' => 'auto', 'content' => str_repeat('RFhFMgIBAA', 8)];
    }

    /**
     * @param  array<string, mixed>  $overrides
     * @return array<string, mixed>
     */
    private static function protectedPaste(array $overrides): array
    {
        return $overrides + ['encrypted' => true, 'syntax' => 'text', 'title' => '', 'display' => 'auto'];
    }
}
