<?php

declare(strict_types=1);

namespace Tests\Feature\Public;

use App\Auth\Middleware\EnsureSessionIsValid;
use App\Support\Http\Notices;
use Illuminate\Support\Facades\Http;
use Tests\Feature\Public\Concerns\FakesCore;
use Tests\Support\ReadsViews;
use Tests\TestCase;

final class PasteActionsTest extends TestCase
{
    use FakesCore;
    use ReadsViews;

    private const ID = 'Ab3dE5gH9jK1';

    private const TOKEN = 'dlt_AbCdEfGhIjKlMnOpQrStUvWxYz0123456789-_abcde';

    public function test_download_is_a_sandboxed_plain_text_attachment(): void
    {
        $this->core('GET /pastes/'.self::ID.'/content', Http::response(['paste' => self::paste(['title' => 'evil"; filename="x.html']), 'content' => "<html><script>alert(1)</script>\r\n", 'etag' => null]));
        $response = $this->get('/p/'.self::ID.'/download');
        $response->assertOk();
        $this->assertSame("<html><script>alert(1)</script>\r\n", $response->getContent());
        $response->assertHeader('Content-Type', 'text/plain; charset=utf-8');
        $response->assertHeader('Content-Disposition', 'attachment; filename="'.self::ID.'.txt"');
        $response->assertHeader('Content-Security-Policy', "sandbox; default-src 'none'; frame-ancestors 'none'");
        $response->assertHeader('X-Content-Type-Options', 'nosniff');
        $response->assertHeader('Cache-Control', 'no-store, private');
        $response->assertHeader('Cross-Origin-Resource-Policy', 'same-origin');
        $response->assertHeader('Referrer-Policy', 'no-referrer');
        $response->assertHeader('Accept-Ranges', 'none');
        $response->assertHeaderMissing('ETag');
        $response->assertHeaderMissing('Last-Modified');
    }

    public function test_download_refuses_encrypted_burn_and_redirects_locked(): void
    {
        $this->core('GET /pastes/'.self::ID.'/content', Http::response(['paste' => self::paste(['encrypted' => true, 'syntax' => 'text']), 'content' => '{"v":1}']));
        $this->get('/p/'.self::ID.'/download')->assertStatus(409)->assertSee($this->lang('common.errors.codes.download_encrypted'));

        $this->core('GET /pastes/'.self::ID.'/content', self::coreError(409, 'burn_confirmation_required', ['paste' => self::paste(['burn_after_read' => true])]));
        $this->get('/p/'.self::ID.'/download')->assertStatus(409)->assertSee($this->lang('common.errors.codes.download_burn'));

        $this->core('GET /pastes/'.self::ID.'/content', self::coreError(404, 'not_found'));
        $this->get('/p/'.self::ID.'/download')->assertNotFound();
    }

    public function test_fork_copies_into_the_flash_and_keeps_non_public_visibility(): void
    {
        $this->withoutMiddleware(EnsureSessionIsValid::class);
        $this->actingAs(self::user());
        $this->core('GET /pastes/'.self::ID.'/content', Http::response(['paste' => self::paste(['visibility' => 'unlisted', 'syntax' => 'rust', 'revision' => 3, 'updated_at' => '2026-10-31T10:00:00Z', 'revision_changes' => ['content']]), 'content' => "fn main() {}\n"]));
        $this->post('/p/'.self::ID.'/fork')
            ->assertStatus(303)
            ->assertRedirect('/new')
            ->assertSessionHas('fork_draft', [
                'fork_of' => self::ID, 'fork_rev' => 3, 'title' => 'hello world', 'display' => 'code', 'syntax' => 'rust', 'visibility' => 'unlisted',
                'content' => "fn main() {}\n", 'envelope' => null, 'encrypted' => false,
            ]);
    }

    public function test_a_guest_fork_renders_the_prefilled_form_without_a_session(): void
    {
        $this->core('GET /pastes/'.self::ID.'/content', Http::response(['paste' => self::paste(['visibility' => 'unlisted', 'syntax' => 'rust', 'revision' => 3, 'updated_at' => '2026-10-31T10:00:00Z', 'revision_changes' => ['content']]), 'content' => "fn main() {}\n"]));
        $response = $this->post('/p/'.self::ID.'/fork')->assertOk()->assertViewIs('paste.new');
        $values = $this->viewArray($response, 'values');
        $picked = array_intersect_key($values, array_flip(['fork_of', 'fork_rev', 'content', 'visibility']));
        ksort($picked);
        $this->assertSame(['content' => "fn main() {}\n", 'fork_of' => self::ID, 'fork_rev' => 3, 'visibility' => 'unlisted'], $picked);
        $this->assertSame([], $response->headers->getCookies());
    }

    public function test_fork_copies_the_display_with_a_syntax_the_form_accepts(): void
    {
        $this->withoutMiddleware(EnsureSessionIsValid::class);
        $this->actingAs(self::user());
        foreach ([
            [['display' => 'auto', 'syntax' => 'python', 'syntax_detected' => true], 'auto', 'auto'],
            [['display' => 'text', 'syntax' => 'text'], 'text', 'text'],
            [['display' => 'code', 'syntax' => 'go', 'syntax_detected' => true], 'code', 'auto'],
            [['display' => 'code', 'syntax' => 'go'], 'code', 'go'],
        ] as [$paste, $display, $syntax]) {
            $this->core('GET /pastes/'.self::ID.'/content', Http::response(['paste' => self::paste($paste), 'content' => "x\n"]));
            $this->post('/p/'.self::ID.'/fork')->assertStatus(303)->assertSessionHas('fork_draft.display', $display)->assertSessionHas('fork_draft.syntax', $syntax);
        }
        $this->core('GET /pastes/'.self::ID.'/revisions/2/content', Http::response([
            'paste' => self::paste(['display' => 'auto', 'syntax' => 'text', 'revision' => 3, 'updated_at' => '2026-10-31T10:00:00Z', 'revision_changes' => ['display']]),
            'revision' => self::revision(['revision' => 2, 'display' => 'code', 'syntax' => 'rust', 'changes' => ['syntax']]),
            'content' => "old\n",
            'etag' => null,
        ]));
        $this->post('/p/'.self::ID.'/fork', ['revision' => '2'])->assertSessionHas('fork_draft.display', 'code')->assertSessionHas('fork_draft.syntax', 'rust');
    }

    public function test_fork_of_an_older_revision_reads_that_revision(): void
    {
        $this->withoutMiddleware(EnsureSessionIsValid::class);
        $this->actingAs(self::user());
        $this->core('GET /pastes/'.self::ID.'/revisions/2/content', Http::response([
            'paste' => self::paste(['revision' => 3, 'updated_at' => '2026-10-31T10:00:00Z', 'revision_changes' => ['content']]),
            'revision' => self::revision(['revision' => 2, 'title' => 'old title', 'changes' => ['title']]),
            'content' => "old\n",
            'etag' => null,
        ]));
        $this->post('/p/'.self::ID.'/fork', ['revision' => '2'])->assertStatus(303)->assertSessionHas('fork_draft.fork_rev', 2)->assertSessionHas('fork_draft.title', 'old title');
        $this->post('/p/'.self::ID.'/fork', ['revision' => '0'])->assertNotFound();
        $this->post('/p/'.self::ID.'/fork', ['revision' => '02'])->assertNotFound();
        $this->post('/p/'.self::ID.'/fork', ['revision' => '101'])->assertNotFound();
    }

    public function test_fork_of_an_encrypted_paste_keeps_only_the_envelope(): void
    {
        $this->withoutMiddleware(EnsureSessionIsValid::class);
        $this->actingAs(self::user());
        $envelope = str_repeat('A', 600);
        $this->core('GET /pastes/'.self::ID.'/content', Http::response(['paste' => self::paste(['encrypted' => true, 'syntax' => 'text', 'title' => '']), 'content' => $envelope]));
        $this->post('/p/'.self::ID.'/fork')->assertStatus(303)
            ->assertSessionHas('fork_draft.envelope', $envelope)
            ->assertSessionHas('fork_draft.content', '')
            ->assertSessionHas('fork_draft.encrypted', true);
    }

    public function test_fork_is_refused_for_ephemeral_locked_and_inactive_pastes(): void
    {
        $this->core('GET /pastes/'.self::ID.'/content', self::coreError(409, 'burn_confirmation_required', ['paste' => self::paste()]));
        $this->post('/p/'.self::ID.'/fork')->assertStatus(409)->assertSessionMissing('fork_draft');
        $this->core('GET /pastes/'.self::ID.'/content', self::coreError(409, 'view_confirmation_required', ['paste' => self::paste()]));
        $this->post('/p/'.self::ID.'/fork')->assertStatus(409);
        $this->core('GET /pastes/'.self::ID.'/content', self::coreError(403, 'password_required', ['paste' => self::paste()]));
        $this->post('/p/'.self::ID.'/fork')->assertStatus(409);
        $this->core('GET /pastes/'.self::ID.'/content', Http::response(['paste' => self::paste(['status' => 'hidden']), 'content' => 'x']));
        $this->post('/p/'.self::ID.'/fork')->assertStatus(409)->assertSessionMissing('fork_draft');
        $this->core('GET /pastes/'.self::ID.'/content', Http::response(['paste' => self::paste(['max_views' => 3, 'views_left' => 3, 'comments_enabled' => false]), 'content' => 'x']));
        $this->post('/p/'.self::ID.'/fork')->assertStatus(409);
        $this->get('/p/'.self::ID.'/fork')->assertNotFound();
        $this->post('/p/'.self::ID.'/clone')->assertNotFound();
    }

    public function test_anonymous_delete_by_token(): void
    {
        $this->core('GET /pastes/'.self::ID.'/meta', Http::response(['paste' => self::paste(['owner_id' => null, 'owner_name' => null]), 'viewer' => self::viewer(['can_delete' => true])]));
        $form = $this->get('/p/'.self::ID.'/delete');
        $form->assertOk()->assertSee('name="delete_token"', false)->assertViewHas('byToken', true);

        $this->post('/p/'.self::ID.'/delete', ['delete_token' => 'dlt_tooshort'])
            ->assertStatus(422)->assertViewIs('paste.delete')->assertSee($this->lang('public.errors.delete_token_invalid'));
        $this->assertSame([], $this->coreRequests('POST /pastes/'.self::ID.'/delete'));

        $this->core('POST /pastes/'.self::ID.'/delete', self::coreError(403, 'delete_token_invalid'));
        $refused = $this->post('/p/'.self::ID.'/delete', ['delete_token' => self::TOKEN])->assertStatus(422)->assertViewIs('paste.delete');
        $this->assertSame([], $refused->headers->getCookies());

        $this->core('POST /pastes/'.self::ID.'/delete', Http::response(null, 204));
        $done = $this->post('/p/'.self::ID.'/delete', ['delete_token' => ' '.self::TOKEN.' '])->assertStatus(303)->assertRedirect('/');
        $done->assertCookie(Notices::COOKIE, 'delete_done');
        $this->assertNull(session('notice'));
        $requests = $this->coreRequests('POST /pastes/'.self::ID.'/delete');
        $this->assertSame(['delete_token' => self::TOKEN], $this->coreBody(end($requests) ?: $requests[0]));
    }

    public function test_owner_delete_and_forbidden_delete(): void
    {
        $this->core('GET /pastes/'.self::ID.'/meta', Http::response(['paste' => self::paste(), 'viewer' => self::viewer(['is_owner' => true, 'can_delete' => true])]));
        $this->get('/p/'.self::ID.'/delete')->assertOk()->assertDontSee('name="delete_token"', false)->assertViewHas('byToken', false);

        $this->core('POST /pastes/'.self::ID.'/delete', Http::response(null, 204));
        $this->post('/p/'.self::ID.'/delete')->assertStatus(303)->assertRedirect('/');
        [$request] = $this->coreRequests('POST /pastes/'.self::ID.'/delete');
        $this->assertSame(['delete_token' => null], $this->coreBody($request));

        $this->core('GET /pastes/'.self::ID.'/meta', Http::response(['paste' => self::paste(), 'viewer' => self::viewer()]));
        $this->get('/p/'.self::ID.'/delete')->assertStatus(403)->assertSee($this->lang('common.errors.codes.delete_forbidden'));

        $this->core('POST /pastes/'.self::ID.'/delete', self::coreError(403, 'forbidden'));
        $this->post('/p/'.self::ID.'/delete')->assertStatus(403);
    }
}
