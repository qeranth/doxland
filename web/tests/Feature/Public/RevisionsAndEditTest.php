<?php

declare(strict_types=1);

namespace Tests\Feature\Public;

use App\Auth\Middleware\EnsureSessionIsValid;
use App\Core\Data\Diff;
use Illuminate\Support\Facades\Http;
use Tests\Feature\Public\Concerns\FakesCore;
use Tests\Support\ReadsViews;
use Tests\TestCase;
use Tests\Unit\Public\Round3DataTest;

final class RevisionsAndEditTest extends TestCase
{
    use FakesCore;
    use ReadsViews;

    private const ID = 'Ab3dE5gH9jK1';

    /**
     * @param  array<string, mixed>  $overrides
     * @return array<string, mixed>
     */
    private static function edited(int $revision = 3, array $overrides = []): array
    {
        return self::paste(['revision' => $revision, 'updated_at' => '2026-10-31T10:00:00Z', 'revision_changes' => ['content']] + $overrides);
    }

    public function test_history_lists_revisions_newest_first(): void
    {
        $this->core('GET /pastes/'.self::ID.'/revisions', Http::response([
            'paste' => self::edited(2),
            'viewer' => self::viewer(['is_owner' => true]),
            'items' => [
                self::revision(['revision' => 2, 'current' => true, 'superseded_at' => null, 'changes' => ['content']]),
                self::revision(['revision' => 1]),
            ],
        ]));
        $response = $this->get('/p/'.self::ID.'/history')->assertOk()->assertViewIs('paste.history');
        $this->assertCount(2, $this->viewArray($response, 'revisions'));

        $this->core('GET /pastes/'.self::ID.'/revisions', Http::response([
            'paste' => self::edited(3),
            'viewer' => self::viewer(),
            'items' => [self::revision(['revision' => 2, 'current' => true, 'superseded_at' => null, 'changes' => ['content']])],
        ]));
        $this->get('/p/'.self::ID.'/history')->assertStatus(503);
    }

    public function test_revision_view_redirects_the_current_one_and_refuses_bad_numbers(): void
    {
        $this->core('GET /pastes/'.self::ID.'/revisions/2/view', Http::response([
            'paste' => self::edited(3),
            'viewer' => self::viewer(),
            'revision' => self::revision(['revision' => 2, 'changes' => ['title'], 'title' => 'older']),
            'content' => self::highlighted([[['tx', 'older text']]]),
        ]));
        $response = $this->get('/p/'.self::ID.'/rev/2')->assertOk()->assertViewIs('paste.revision')->assertSee('older text');
        $this->assertSame(3, $response->viewData('total'));
        $this->assertStringContainsString('trusted-types doxland doxland-nav', (string) $response->headers->get('Content-Security-Policy'));

        $this->core('GET /pastes/'.self::ID.'/revisions/3/view', Http::response([
            'paste' => self::edited(3),
            'viewer' => self::viewer(),
            'revision' => self::revision(['revision' => 3, 'current' => true, 'superseded_at' => null, 'changes' => ['content']]),
            'content' => self::highlighted([[['tx', 'x']]]),
        ]));
        $this->get('/p/'.self::ID.'/rev/3')->assertStatus(301)->assertRedirect('/p/'.self::ID);
        foreach (['0', '01', '101', 'x', '-1'] as $bad) {
            $this->get('/p/'.self::ID.'/rev/'.$bad)->assertNotFound();
        }

        $this->core('GET /pastes/'.self::ID.'/revisions/2/view', self::coreError(410, 'gone', ['reason' => 'revision_removed']));
        $this->get('/p/'.self::ID.'/rev/2')->assertStatus(410);
        $this->core('GET /pastes/'.self::ID.'/revisions/2/view', self::coreError(409, 'burn_confirmation_required', ['paste' => self::paste(['burn_after_read' => true])]));
        $this->get('/p/'.self::ID.'/rev/2')->assertStatus(303)->assertRedirect('/p/'.self::ID);
        $this->core('GET /pastes/'.self::ID.'/revisions/2/view', Http::response([
            'paste' => self::edited(3),
            'viewer' => self::viewer(),
            'revision' => self::revision(['revision' => 1]),
            'content' => self::highlighted([[['tx', 'x']]]),
        ]));
        $this->get('/p/'.self::ID.'/rev/2')->assertStatus(503);
    }

    public function test_revision_views_carry_no_unlock_token(): void
    {
        $this->core('GET /pastes/'.self::ID.'/revisions/1/view', Http::response([
            'paste' => self::edited(2),
            'viewer' => self::viewer(),
            'revision' => self::revision(),
            'content' => self::highlighted([[['tx', 'x']]]),
        ]));
        $this->withSession(['unlock' => [[self::ID, 'ut1.'.(time() + 600).'.'.str_repeat('A', 43)]]])->get('/p/'.self::ID.'/rev/1')->assertOk();
        [$request] = $this->coreRequests('GET /pastes/'.self::ID.'/revisions/1/view');
        $this->assertSame(self::CORE.'/internal/v1/pastes/'.self::ID.'/revisions/1/view', $request->url());
    }

    public function test_owners_remove_old_revisions_with_confirmation(): void
    {
        $this->withoutMiddleware(EnsureSessionIsValid::class);
        $user = self::user();
        $this->actingAs($user)->post('/p/'.self::ID.'/rev/1/remove')->assertRedirect('/p/'.self::ID.'/history');
        $this->assertSame([], $this->coreRequests('POST /pastes/'.self::ID.'/revisions/1/remove'));

        $this->core('POST /pastes/'.self::ID.'/revisions/1/remove', Http::response(['revision' => self::revision(['title' => '', 'size_bytes' => 0, 'line_count' => 0, 'removed' => ['at' => '2026-10-31T11:00:00Z', 'by' => 'owner']])]));
        $this->actingAs($user)->post('/p/'.self::ID.'/rev/1/remove', ['confirm' => '1'])->assertRedirect('/p/'.self::ID.'/history')->assertSessionHas('notice.type', 'ok');
        $this->core('POST /pastes/'.self::ID.'/revisions/1/remove', self::coreError(409, 'invalid_transition'));
        $this->actingAs($user)->post('/p/'.self::ID.'/rev/1/remove', ['confirm' => '1'])->assertSessionHas('notice.type', 'error');
        $this->core('POST /pastes/'.self::ID.'/revisions/1/remove', self::coreError(403, 'forbidden'));
        $this->actingAs($user)->post('/p/'.self::ID.'/rev/1/remove', ['confirm' => '1'])->assertForbidden();

        $this->app['auth']->guard('web')->logout();
        $this->post('/p/'.self::ID.'/rev/1/remove', ['confirm' => '1'])->assertRedirect('/login');
    }

    public function test_diffs_are_ordered_validated_and_never_html_from_core(): void
    {
        $this->get('/p/'.self::ID.'/diff/2/2')->assertNotFound();
        $this->get('/p/'.self::ID.'/diff/3/2')->assertStatus(301)->assertRedirect('/p/'.self::ID.'/diff/2/3');
        $this->get('/p/'.self::ID.'/diff/0/2')->assertNotFound();

        $this->core('GET /pastes/'.self::ID.'/diff/2/3', Http::response(['paste' => self::edited(3), 'diff' => Round3DataTest::diffJson()]));
        $this->core('GET /pastes/'.self::ID.'/meta', Http::response(['paste' => self::edited(3), 'viewer' => self::viewer()]));
        $response = $this->get('/p/'.self::ID.'/diff/2/3')->assertOk()->assertViewIs('paste.diff');
        $this->assertInstanceOf(Diff::class, $response->viewData('diff'));
        $this->assertNull($response->viewData('envelopeA'));
        $html = (string) $response->getContent();
        $this->assertStringNotContainsString('<script>', mb_substr($html, mb_strpos($html, '<main') ?: 0));

        $broken = Round3DataTest::diffJson();
        $broken['to'] = 4;
        $this->core('GET /pastes/'.self::ID.'/diff/2/3', Http::response(['paste' => self::edited(3), 'diff' => $broken]));
        $this->get('/p/'.self::ID.'/diff/2/3')->assertStatus(503);
        $this->core('GET /pastes/'.self::ID.'/diff/2/3', self::coreError(503, 'overloaded'));
        $this->get('/p/'.self::ID.'/diff/2/3')->assertStatus(503);
        $this->core('GET /pastes/'.self::ID.'/diff/2/3', self::coreError(410, 'gone', ['reason' => 'revision_removed']));
        $this->get('/p/'.self::ID.'/diff/2/3')->assertStatus(410);
    }

    public function test_encrypted_diffs_hand_both_envelopes_to_the_browser(): void
    {
        $encrypted = self::edited(3, ['encrypted' => true, 'syntax' => 'text', 'title' => '', 'e2e' => ['v' => 2, 'id' => str_repeat('A', 43), 'mode' => 'key']]);
        $this->core('GET /pastes/'.self::ID.'/diff/1/3', self::coreError(409, 'not_diffable'));
        $this->core('GET /pastes/'.self::ID.'/meta', Http::response(['paste' => $encrypted, 'viewer' => self::viewer()]));
        foreach ([1 => '</script>envelope-one', 3 => 'envelope-three'] as $n => $envelope) {
            $this->core('GET /pastes/'.self::ID.'/revisions/'.$n.'/content', Http::response([
                'paste' => $encrypted,
                'revision' => self::revision(['revision' => $n, 'current' => $n === 3, 'superseded_at' => $n === 3 ? null : '2026-10-31T10:00:00Z', 'changes' => $n === 1 ? ['created'] : ['content'], 'title' => '']),
                'content' => $envelope,
                'etag' => null,
            ]));
        }
        $response = $this->get('/p/'.self::ID.'/diff/1/3')->assertOk();
        $this->assertNull($response->viewData('diff'));
        $this->assertStringNotContainsString('</script>', $this->viewText($response, 'envelopeA'));
        $this->assertSame('</script>envelope-one', json_decode($this->viewText($response, 'envelopeA'), false, 2, JSON_THROW_ON_ERROR));
        $this->assertStringContainsString("'wasm-unsafe-eval'", (string) $response->headers->get('Content-Security-Policy'));
        $this->assertStringContainsString('worker-src \'self\' blob:', (string) $response->headers->get('Content-Security-Policy'));
    }

    public function test_fork_lists_page_with_cursors(): void
    {
        $this->core('GET /pastes/'.self::ID.'/meta', Http::response(['paste' => self::paste(), 'viewer' => self::viewer()]));
        $this->core('GET /pastes/'.self::ID.'/forks', Http::response(['items' => [self::paste(['id' => 'Fork00000001', 'forked_from' => ['paste_id' => self::ID, 'revision' => 1]])], 'next' => 'AbCdEfGhIjKlMnOpQr']));
        $response = $this->get('/p/'.self::ID.'/forks')->assertOk()->assertViewIs('paste.forks');
        $this->assertSame('http://127.0.0.1/p/'.self::ID.'/forks/after/AbCdEfGhIjKlMnOpQr', $response->viewData('next'));
        $this->get('/p/'.self::ID.'/forks/after/AbCdEfGhIjKlMnOpQr')->assertOk();
        $requests = $this->coreRequests('GET /pastes/'.self::ID.'/forks');
        $this->assertStringEndsWith('?limit=50', $requests[0]->url());
        $this->assertStringEndsWith('?limit=50&after=AbCdEfGhIjKlMnOpQr', $requests[1]->url());
    }

    public function test_only_the_owner_reaches_the_edit_form(): void
    {
        $this->withoutMiddleware(EnsureSessionIsValid::class);
        $this->get('/p/'.self::ID.'/edit')->assertRedirect('/login/back/p/'.self::ID.'/edit');
        $user = self::user();
        $this->core('GET /pastes/'.self::ID.'/meta', Http::response(['paste' => self::paste(), 'viewer' => self::viewer()]));
        $this->actingAs($user)->get('/p/'.self::ID.'/edit')->assertForbidden();
        $this->core('GET /pastes/'.self::ID.'/meta', Http::response(['paste' => self::paste(['burn_after_read' => true, 'comments_enabled' => false]), 'viewer' => self::viewer(['is_owner' => true, 'can_edit' => true])]));
        $this->actingAs($user)->get('/p/'.self::ID.'/edit')->assertStatus(409);
        $this->core('GET /pastes/'.self::ID.'/meta', Http::response(['paste' => self::edited(100), 'viewer' => self::viewer(['is_owner' => true, 'can_edit' => true])]));
        $this->actingAs($user)->get('/p/'.self::ID.'/edit')->assertStatus(409);

        $this->core('GET /pastes/'.self::ID.'/meta', Http::response(['paste' => self::paste(['syntax_detected' => true]), 'viewer' => self::viewer(['is_owner' => true, 'can_edit' => true])]));
        $this->core('GET /pastes/'.self::ID.'/content', Http::response(['paste' => self::paste(), 'content' => "print(1)\n", 'etag' => null]));
        $form = $this->actingAs($user)->get('/p/'.self::ID.'/edit')->assertOk()->assertViewIs('paste.edit');
        $this->assertSame(['title' => 'hello world', 'content' => "print(1)\n", 'display' => 'auto', 'syntax' => 'auto', 'visibility' => 'public', 'expiry' => 'keep', 'message' => ''], $form->viewData('values'));
        $this->assertSame(['auto', 'text', 'code'], $form->viewData('displays'));
        $this->assertSame(1, $form->viewData('baseRevision'));
        $this->assertNotContains('keep', $this->viewArray($form, 'expiries'));
    }

    public function test_an_edit_creates_one_revision_and_a_replay_does_not_repeat_it(): void
    {
        $this->withoutMiddleware(EnsureSessionIsValid::class);
        $user = self::user();
        $this->core('GET /pastes/'.self::ID.'/meta', Http::response(['paste' => self::paste(), 'viewer' => self::viewer(['is_owner' => true, 'can_edit' => true])]));
        $this->core('POST /pastes/'.self::ID.'/revisions', Http::response([
            'paste' => self::edited(2),
            'revision' => self::revision(['revision' => 2, 'current' => true, 'superseded_at' => null, 'changes' => ['content']]),
            'detection' => ['syntax' => 'python', 'confidence' => 0.91, 'source' => 'model'],
        ], 201));
        $this->actingAs($user);
        $token = $this->formToken('edit');
        $fields = ['form_token' => $token, 'base_revision' => '1', 'title' => 'hello world', 'content' => "print(2)\r\n", 'syntax' => 'auto', 'visibility' => 'public', 'expiry' => 'keep', 'message' => 'bump'];
        $this->post('/p/'.self::ID.'/edit', $fields)->assertStatus(303)->assertRedirect('/p/'.self::ID)->assertSessionHas('notice.type', 'ok');
        [$request] = $this->coreRequests('POST /pastes/'.self::ID.'/revisions');
        $this->assertSame([
            'base_revision' => 1, 'title' => 'hello world', 'content' => "print(2)\n", 'syntax' => 'auto', 'display' => null,
            'visibility' => null, 'expiry' => 'keep', 'message' => 'bump', 'e2e' => null,
        ], $this->coreBody($request));
        $this->assertStringStartsWith('user:', self::header($request, 'X-Doxland-Actor'));

        $this->post('/p/'.self::ID.'/edit', $fields)->assertStatus(303)->assertRedirect('/p/'.self::ID)
            ->assertSessionHas('notice.text', $this->lang('validation.forms.revision_already_saved'));
        $this->assertCount(1, $this->coreRequests('POST /pastes/'.self::ID.'/revisions'));
    }

    public function test_edit_validation_and_core_refusals_re_render_the_form(): void
    {
        $this->withoutMiddleware(EnsureSessionIsValid::class);
        $user = self::user();
        $this->core('GET /pastes/'.self::ID.'/meta', Http::response(['paste' => self::paste(), 'viewer' => self::viewer(['is_owner' => true, 'can_edit' => true])]));
        $base = ['base_revision' => '1', 'title' => 't', 'content' => 'c', 'syntax' => 'python', 'visibility' => 'public', 'expiry' => 'keep', 'message' => ''];

        $bad = $this->actingAs($user)->post('/p/'.self::ID.'/edit', ['form_token' => $this->formToken('edit'), 'message' => "two\nlines", 'syntax' => 'cobol99', 'expiry' => '2y'] + $base)->assertStatus(422);
        $this->assertSame(['invalid'], $this->fieldError($bad, 'message'));
        $this->assertSame(['unknown_syntax'], $this->fieldError($bad, 'syntax'));
        $this->assertSame(['unknown_expiry'], $this->fieldError($bad, 'expiry'));
        $this->actingAs($user)->post('/p/'.self::ID.'/edit', ['form_token' => $this->formToken('edit'), 'base_revision' => '100'] + $base)->assertStatus(422);
        $this->actingAs($user)->post('/p/'.self::ID.'/edit', ['form_token' => 'forged'] + $base)->assertStatus(422);
        $this->assertSame([], $this->coreRequests('POST /pastes/'.self::ID.'/revisions'));

        $this->core('POST /pastes/'.self::ID.'/revisions', self::coreError(409, 'revision_conflict', ['paste' => self::edited(3)]));
        $conflict = $this->actingAs($user)->post('/p/'.self::ID.'/edit', ['form_token' => $this->formToken('edit')] + $base)->assertStatus(409);
        $this->assertSame(['revision_conflict'], $this->fieldError($conflict, '_form'));
        $this->assertSame(3, $conflict->viewData('baseRevision'));
        $this->assertSame('c', $this->viewArray($conflict, 'values')['content']);
        $this->assertSame('http://127.0.0.1/p/'.self::ID.'/diff/1/3', $conflict->viewData('conflictDiff'));

        foreach (['no_change' => 409, 'limit_reached' => 409] as $code => $status) {
            $this->core('POST /pastes/'.self::ID.'/revisions', self::coreError($status, $code));
            $this->assertSame([$code], $this->fieldError($this->actingAs($user)->post('/p/'.self::ID.'/edit', ['form_token' => $this->formToken('edit')] + $base)->assertStatus($status), '_form'));
        }
        $this->core('POST /pastes/'.self::ID.'/revisions', self::coreError(451, 'blocked'));
        $this->actingAs($user)->post('/p/'.self::ID.'/edit', ['form_token' => $this->formToken('edit')] + $base)->assertStatus(451);
        $this->core('POST /pastes/'.self::ID.'/revisions', self::coreError(429, 'rate_limited', ['retry_after' => 30]));
        $this->actingAs($user)->post('/p/'.self::ID.'/edit', ['form_token' => $this->formToken('edit')] + $base)->assertStatus(429)->assertHeader('Retry-After', '30');
        $this->core('POST /pastes/'.self::ID.'/revisions', self::coreError(422, 'validation_failed', ['fields' => ['password' => ['required']]]));
        $this->actingAs($user)->post('/p/'.self::ID.'/edit', ['form_token' => $this->formToken('edit')] + $base)
            ->assertStatus(422)
            ->assertSee('[!] '.__('public.edit.errors.invalid'), false);
    }

    public function test_encrypted_edits_keep_titles_and_messages_sealed(): void
    {
        $this->withoutMiddleware(EnsureSessionIsValid::class);
        $user = self::user();
        $paste = self::paste(['encrypted' => true, 'visibility' => 'unlisted', 'syntax' => 'text', 'title' => '', 'e2e' => ['v' => 2, 'id' => str_repeat('A', 43), 'mode' => 'key']]);
        $this->core('GET /pastes/'.self::ID.'/meta', Http::response(['paste' => $paste, 'viewer' => self::viewer(['is_owner' => true, 'can_edit' => true])]));
        $this->core('GET /pastes/'.self::ID.'/content', Http::response(['paste' => $paste, 'content' => 'RFhFMg', 'etag' => null]));
        $form = $this->actingAs($user)->get('/p/'.self::ID.'/edit')->assertOk();
        $this->assertSame('', $this->viewArray($form, 'values')['content']);
        $this->assertStringContainsString("'wasm-unsafe-eval'", (string) $form->headers->get('Content-Security-Policy'));

        $base = ['base_revision' => '1', 'title' => '', 'content' => str_repeat('A', 700), 'syntax' => 'text', 'visibility' => 'unlisted', 'expiry' => 'keep', 'message' => ''];
        $public = $this->actingAs($user)->post('/p/'.self::ID.'/edit', ['form_token' => $this->formToken('edit'), 'visibility' => 'public'] + $base)->assertStatus(422);
        $this->assertSame(['e2e_not_public'], $this->fieldError($public, 'visibility'));
        $sealed = $this->actingAs($user)->post('/p/'.self::ID.'/edit', ['form_token' => $this->formToken('edit'), 'title' => 'leak', 'message' => 'leak'] + $base)->assertStatus(422);
        $this->assertSame(['encrypted_title_sealed'], $this->fieldError($sealed, 'title'));
        $this->assertSame(['encrypted_message_sealed'], $this->fieldError($sealed, 'message'));

        $this->core('POST /pastes/'.self::ID.'/revisions', Http::response([
            'paste' => self::edited(2, ['encrypted' => true, 'visibility' => 'unlisted', 'syntax' => 'text', 'title' => '', 'e2e' => ['v' => 2, 'id' => str_repeat('B', 42).'A', 'mode' => 'key']]),
            'revision' => self::revision(['revision' => 2, 'current' => true, 'superseded_at' => null, 'changes' => ['content'], 'title' => '', 'syntax' => 'text']),
            'detection' => null,
        ], 201));
        $this->actingAs($user)->post('/p/'.self::ID.'/edit', ['form_token' => $this->formToken('edit')] + $base)->assertStatus(303);
        [$request] = $this->coreRequests('POST /pastes/'.self::ID.'/revisions');
        $body = $this->coreBody($request);
        $this->assertNull($body['title']);
        $this->assertNull($body['syntax']);
        $this->assertSame('', $body['message']);
        $this->assertNull($body['e2e']);
    }

    public function test_revision_as_routes_select_their_view_and_redirect_to_canonical_ones(): void
    {
        $older = self::revision(['revision' => 2, 'changes' => ['syntax'], 'display' => 'code', 'syntax' => 'python', 'size_bytes' => 4]);
        $this->core('GET /pastes/'.self::ID.'/revisions/2/view', Http::response([
            'paste' => self::edited(3, ['display' => 'auto', 'syntax' => 'text', 'kind' => 'text', 'lang' => 'en', 'dir' => 'ltr']),
            'viewer' => self::viewer(),
            'revision' => $older,
            'content' => self::documentContent(self::textDocument("x=1\n", ['view' => 'text'])),
        ]));
        $response = $this->get('/p/'.self::ID.'/rev/2/as/text')->assertOk()->assertViewIs('paste.revision');
        [$request] = $this->coreRequests('GET /pastes/'.self::ID.'/revisions/2/view');
        $this->assertStringEndsWith('/revisions/2/view?as=text', $request->url());
        $response->assertViewHas('view', 'text');
        $response->assertViewHas('display', 'code');
        $response->assertViewHas('canonical', 'http://127.0.0.1/p/'.self::ID.'/rev/2');
        $response->assertViewHas('copyText', "x=1\n");
        $response->assertViewHas('viewSwitch', [
            ['view' => 'code', 'url' => 'http://127.0.0.1/p/'.self::ID.'/rev/2', 'current' => false],
            ['view' => 'text', 'url' => 'http://127.0.0.1/p/'.self::ID.'/rev/2/as/text', 'current' => true],
        ]);

        $this->core('GET /pastes/'.self::ID.'/revisions/2/view', Http::response([
            'paste' => self::edited(3, ['display' => 'auto', 'syntax' => 'text', 'kind' => 'text', 'lang' => 'en', 'dir' => 'ltr']),
            'viewer' => self::viewer(),
            'revision' => $older,
            'content' => self::documentContent(self::codeDocument("x=1\n")),
        ]));
        $this->get('/p/'.self::ID.'/rev/2/as/code')->assertStatus(301)->assertRedirect('http://127.0.0.1/p/'.self::ID.'/rev/2');

        $current = self::revision(['revision' => 3, 'current' => true, 'superseded_at' => null, 'changes' => ['content'], 'display' => 'auto', 'syntax' => 'text']);
        $this->core('GET /pastes/'.self::ID.'/revisions/3/view', Http::response([
            'paste' => self::edited(3, ['display' => 'auto', 'syntax' => 'text', 'kind' => 'text', 'lang' => 'en', 'dir' => 'ltr']),
            'viewer' => self::viewer(),
            'revision' => $current,
            'content' => self::documentContent(self::codeDocument("x=1\n", 'text')),
        ]));
        $this->get('/p/'.self::ID.'/rev/3/as/code')->assertStatus(301)->assertRedirect('http://127.0.0.1/p/'.self::ID.'/as/code');
        $this->get('/p/'.self::ID.'/rev/3')->assertStatus(301)->assertRedirect('http://127.0.0.1/p/'.self::ID);
    }

    public function test_a_refused_revision_document_falls_back_to_the_revision_text(): void
    {
        $older = self::revision(['revision' => 2, 'changes' => ['content'], 'display' => 'auto', 'syntax' => 'text', 'size_bytes' => 9]);
        $this->core('GET /pastes/'.self::ID.'/revisions/2/view', Http::response([
            'paste' => self::edited(3),
            'viewer' => self::viewer(),
            'revision' => $older,
            'content' => self::documentContent(self::patched(self::textDocument("<i>old</i>\n"), 'engine', 0)),
        ]));
        $this->core('GET /pastes/'.self::ID.'/revisions/2/content', Http::response(['paste' => self::edited(3), 'revision' => $older, 'content' => "<i>old</i>\n", 'etag' => null]));
        $response = $this->get('/p/'.self::ID.'/rev/2')->assertOk();
        $response->assertViewHas('document', null);
        $response->assertViewHas('copyText', "<i>old</i>\n");
        $this->assertNotNull($response->viewData('fallback'));
        $this->assertStringNotContainsString('<i>old</i>', (string) $response->getContent());
    }

    public function test_edits_send_display_changes_only_when_the_display_changes(): void
    {
        $this->withoutMiddleware(EnsureSessionIsValid::class);
        $user = self::user();
        $this->core('GET /pastes/'.self::ID.'/meta', Http::response(['paste' => self::paste(['display' => 'auto', 'syntax' => 'text']), 'viewer' => self::viewer(['is_owner' => true, 'can_edit' => true])]));
        $this->core('POST /pastes/'.self::ID.'/revisions', Http::response([
            'paste' => self::edited(2),
            'revision' => self::revision(['revision' => 2, 'current' => true, 'superseded_at' => null, 'changes' => ['display']]),
        ], 201));
        $base = ['base_revision' => '1', 'title' => 'hello world', 'content' => "x\n", 'visibility' => 'public', 'expiry' => 'keep', 'message' => ''];
        foreach ([
            [['display' => 'code', 'syntax' => 'python'], 'code', 'python'],
            [['display' => 'code', 'syntax' => 'auto'], 'code', 'auto'],
            [['display' => 'text', 'syntax' => 'text'], 'text', 'text'],
            [['display' => 'auto', 'syntax' => 'auto'], null, 'auto'],
            [['syntax' => 'text'], null, 'auto'],
        ] as $index => [$fields, $display, $syntax]) {
            $this->actingAs($user)->post('/p/'.self::ID.'/edit', ['form_token' => $this->formToken('edit')] + $fields + $base)->assertStatus(303);
            $body = $this->coreBody($this->coreRequests('POST /pastes/'.self::ID.'/revisions')[$index]);
            $this->assertSame([$display, $syntax], [$body['display'], $body['syntax']], json_encode($fields) ?: '');
        }
        foreach ([
            [['display' => 'auto', 'syntax' => 'rust'], 'syntax', 'conflicts_display'],
            [['display' => 'person', 'syntax' => 'auto'], 'display', 'unknown_display'],
        ] as [$fields, $field, $code]) {
            $response = $this->actingAs($user)->post('/p/'.self::ID.'/edit', ['form_token' => $this->formToken('edit')] + $fields + $base)->assertStatus(422);
            $this->assertSame([$code], $this->fieldError($response, $field));
        }
        $this->assertCount(5, $this->coreRequests('POST /pastes/'.self::ID.'/revisions'));
    }

    public function test_the_edit_form_preselects_the_effective_display(): void
    {
        $this->withoutMiddleware(EnsureSessionIsValid::class);
        $user = self::user();
        foreach ([
            [['syntax' => 'rust'], 'code', 'rust'],
            [['syntax' => 'rust', 'syntax_detected' => true], 'auto', 'auto'],
            [['display' => 'text', 'syntax' => 'text'], 'text', 'text'],
            [['display' => 'code', 'syntax' => 'go', 'syntax_detected' => true], 'code', 'auto'],
        ] as [$paste, $display, $syntax]) {
            $this->core('GET /pastes/'.self::ID.'/meta', Http::response(['paste' => self::paste($paste), 'viewer' => self::viewer(['is_owner' => true, 'can_edit' => true])]));
            $this->core('GET /pastes/'.self::ID.'/content', Http::response(['paste' => self::paste($paste), 'content' => "x\n", 'etag' => null]));
            $values = $this->viewArray($this->actingAs($user)->get('/p/'.self::ID.'/edit')->assertOk(), 'values');
            $this->assertSame([$display, $syntax], [$values['display'], $values['syntax']], json_encode($paste) ?: '');
        }
    }

    public function test_encrypted_edits_refuse_every_display_but_auto(): void
    {
        $this->withoutMiddleware(EnsureSessionIsValid::class);
        $user = self::user();
        $paste = self::paste(['encrypted' => true, 'visibility' => 'unlisted', 'syntax' => 'text', 'title' => '', 'e2e' => ['v' => 2, 'id' => str_repeat('A', 43), 'mode' => 'key']]);
        $this->core('GET /pastes/'.self::ID.'/meta', Http::response(['paste' => $paste, 'viewer' => self::viewer(['is_owner' => true, 'can_edit' => true])]));
        $this->core('GET /pastes/'.self::ID.'/content', Http::response(['paste' => $paste, 'content' => 'RFhFMg', 'etag' => null]));
        $base = ['base_revision' => '1', 'title' => '', 'content' => 'RFhFMgIB', 'syntax' => 'text', 'visibility' => 'public', 'expiry' => 'keep', 'message' => ''];
        $response = $this->actingAs($user)->post('/p/'.self::ID.'/edit', ['form_token' => $this->formToken('edit'), 'display' => 'code'] + $base)->assertStatus(422);
        $this->assertSame(['encrypted_requires_auto'], $this->fieldError($response, 'display'));
        $this->assertSame([], $this->coreRequests('POST /pastes/'.self::ID.'/revisions'));
    }
}
