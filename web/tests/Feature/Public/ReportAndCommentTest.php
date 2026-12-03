<?php

declare(strict_types=1);

namespace Tests\Feature\Public;

use App\Auth\Middleware\EnsureSessionIsValid;
use App\Support\Http\Notices;
use Illuminate\Support\Facades\Http;
use Tests\Feature\Public\Concerns\FakesCore;
use Tests\TestCase;

final class ReportAndCommentTest extends TestCase
{
    use FakesCore;

    private const ID = 'Ab3dE5gH9jK1';

    private const COMMENT = '0199a2b4-0000-7000-8000-000000000001';

    protected function setUp(): void
    {
        parent::setUp();
        $this->core('GET /pastes/'.self::ID.'/meta', Http::response(['paste' => self::paste(), 'viewer' => self::viewer()]));
        $this->core('POST /pow/challenge', Http::response([
            'challenge' => 'v1.report.18.1793427200.AQIDBAUGBwgJCgsMDQ4PEA.'.str_repeat('A', 43),
            'bits' => 18,
            'expires_at' => '2026-10-31T09:10:00Z',
        ]));
    }

    public function test_report_form_for_guests_has_pow_and_every_reason(): void
    {
        $response = $this->get('/p/'.self::ID.'/report');
        $response->assertOk()->assertSee('data-pow-scope="report"', false);
        foreach (['spam', 'malware', 'phishing', 'personal_data', 'copyright', 'harassment', 'illegal', 'other'] as $reason) {
            $response->assertSee('value="'.$reason.'"', false);
        }
        $response->assertDontSee('name="comment_id"', false);
        $this->get('/p/'.self::ID.'/report/c/'.self::COMMENT)->assertOk()->assertSee('<input type="hidden" name="comment_id" value="'.self::COMMENT.'">', false);
    }

    public function test_owner_cannot_report_own_paste(): void
    {
        $this->core('GET /pastes/'.self::ID.'/meta', Http::response(['paste' => self::paste(), 'viewer' => self::viewer(['is_owner' => true, 'can_report' => false])]));
        $this->get('/p/'.self::ID.'/report')->assertStatus(403)->assertSee($this->lang('common.errors.codes.report_forbidden'));
    }

    public function test_filing_a_report(): void
    {
        $this->core('GET /pastes/'.self::ID.'/meta', Http::response(['paste' => self::paste(), 'viewer' => self::viewer()]));
        $this->core('POST /reports', Http::response(['report' => ['id' => self::COMMENT, 'status' => 'open']], 201));
        $this->post('/p/'.self::ID.'/report', ['reason' => 'personal_data', 'details' => '  line 3 has an address  ', 'comment_id' => self::COMMENT])
            ->assertStatus(303)->assertRedirect('/p/'.self::ID)->assertCookie(Notices::COOKIE, 'report_filed');
        [$request] = $this->coreRequests('POST /reports');
        $this->assertSame(['paste_id' => self::ID, 'collection_id' => null, 'comment_id' => self::COMMENT, 'reason' => 'personal_data', 'details' => 'line 3 has an address', 'pow' => null, 'review_token' => null], $this->coreBody($request));

        $this->core('POST /reports', self::coreError(409, 'duplicate_report'));
        $this->post('/p/'.self::ID.'/report', ['reason' => 'spam'])->assertStatus(303)->assertCookie(Notices::COOKIE, 'report_duplicate');
        $this->withCookie(Notices::COOKIE, 'report_duplicate')->get('/p/'.self::ID.'/report')->assertSee($this->lang('public.report.duplicate'))
            ->assertCookieExpired(Notices::COOKIE);
    }

    public function test_browser_line_breaks_in_reports_and_comments_are_sent_as_lf(): void
    {
        $this->withoutMiddleware(EnsureSessionIsValid::class);
        $this->core('POST /reports', Http::response(['report' => ['id' => self::COMMENT, 'status' => 'open']], 201));
        $this->post('/p/'.self::ID.'/report', ['reason' => 'spam', 'details' => "first\r\nsecond\r\n"])->assertStatus(303);
        [$report] = $this->coreRequests('POST /reports');
        $this->assertSame("first\nsecond", $this->coreBody($report)['details']);

        $this->core('POST /pastes/'.self::ID.'/comments', Http::response(['comment' => self::comment()], 201));
        $this->actingAs(self::user())->post('/p/'.self::ID.'/comments', ['form_token' => $this->formToken('comment'), 'body' => "a\r\n\r\nb"])->assertStatus(303);
        [$comment] = $this->coreRequests('POST /pastes/'.self::ID.'/comments');
        $this->assertSame(['body' => "a\n\nb", 'parent_id' => null], $this->coreBody($comment));
    }

    public function test_guest_report_errors_re_render_the_form_without_a_session(): void
    {
        $this->core('GET /pastes/'.self::ID.'/meta', Http::response(['paste' => self::paste(), 'viewer' => self::viewer()]));
        $first = $this->post('/p/'.self::ID.'/report', ['reason' => 'because'])->assertStatus(422)->assertViewIs('paste.report')->assertSee($this->lang('public.errors.report_reason'));
        $this->assertSame([], $first->headers->getCookies());
        $this->post('/p/'.self::ID.'/report', ['reason' => 'spam', 'details' => str_repeat('d', 1001)])->assertStatus(422)->assertViewHas('draftReason', 'spam');
        $this->post('/p/'.self::ID.'/report', ['reason' => 'spam', 'comment_id' => self::COMMENT, 'pow_challenge' => 'v1.paste.x', 'pow_nonce' => '1'])
            ->assertStatus(422)->assertViewHas('commentId', self::COMMENT)->assertViewHas('target', 'comment');
        $this->post('/p/'.self::ID.'/report', ['reason' => 'spam', 'comment_id' => 'not-a-uuid'])->assertNotFound();
        $this->assertSame([], $this->coreRequests('POST /reports'));

        $this->core('POST /reports', self::coreError(429, 'rate_limited', ['retry_after' => 30]));
        $this->post('/p/'.self::ID.'/report', ['reason' => 'spam', 'details' => 'keep me'])
            ->assertStatus(429)->assertViewHas('draftDetails', 'keep me')->assertViewHas('draftReason', 'spam');
    }

    public function test_signed_in_report_errors_redirect_back_with_errors(): void
    {
        $this->withoutMiddleware(EnsureSessionIsValid::class);
        $this->actingAs(self::user());
        $this->post('/p/'.self::ID.'/report', ['reason' => 'because'])->assertStatus(303)->assertRedirect('/p/'.self::ID.'/report')->assertSessionHasErrors('reason');
        $this->core('POST /reports', self::coreError(429, 'rate_limited', ['retry_after' => 30]));
        $this->post('/p/'.self::ID.'/report', ['reason' => 'spam', 'details' => 'keep me'])
            ->assertSessionHasErrors('reason')->assertSessionHas('report_draft', ['details' => 'keep me', 'reason' => 'spam']);
    }

    public function test_guests_cannot_comment(): void
    {
        $this->post('/p/'.self::ID.'/comments', ['form_token' => $this->formToken('comment'), 'body' => 'hi'])->assertRedirect('/login');
        $this->post('/comments/'.self::COMMENT.'/delete', ['paste_id' => self::ID])->assertRedirect('/login');
        $this->assertSame([], $this->coreRequests('POST /pastes/'.self::ID.'/comments'));
    }

    public function test_signed_in_comments(): void
    {
        $this->withoutMiddleware(EnsureSessionIsValid::class);
        $user = self::user();
        $this->core('POST /pastes/'.self::ID.'/comments', Http::response(['comment' => self::comment()], 201));
        $this->actingAs($user)->post('/p/'.self::ID.'/comments', ['form_token' => $this->formToken('comment'), 'body' => "  <b>hi</b>\n  "])
            ->assertStatus(303)->assertRedirect('/p/'.self::ID.'#c-0199a2b4-0000-7000-8000-00000000c001')->assertSessionHas('notice.type', 'ok');
        [$request] = $this->coreRequests('POST /pastes/'.self::ID.'/comments');
        $this->assertSame(['body' => '<b>hi</b>', 'parent_id' => null], $this->coreBody($request));
        $this->assertSame('user:0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b:user', $request->header('X-Doxland-Actor')[0]);

        $this->actingAs($user)->post('/p/'.self::ID.'/comments', ['form_token' => $this->formToken('comment'), 'body' => '   '])->assertSessionHasErrors('body');
        $this->actingAs($user)->post('/p/'.self::ID.'/comments', ['form_token' => $this->formToken('comment'), 'body' => str_repeat('c', 2001)])->assertSessionHasErrors('body');
        $this->assertCount(1, $this->coreRequests('POST /pastes/'.self::ID.'/comments'));

        $this->core('POST /pastes/'.self::ID.'/comments', self::coreError(409, 'comments_disabled'));
        $this->actingAs($user)->post('/p/'.self::ID.'/comments', ['form_token' => $this->formToken('comment'), 'body' => 'x'])->assertSessionHasErrors('body');

        $this->core('POST /comments/'.self::COMMENT.'/delete', Http::response(null, 204));
        $this->actingAs($user)->post('/comments/'.self::COMMENT.'/delete', ['paste_id' => self::ID])->assertStatus(303)->assertRedirect('/p/'.self::ID);
        $this->actingAs($user)->post('/comments/'.self::COMMENT.'/delete', ['paste_id' => '//evil.example'])->assertNotFound();
        $this->core('POST /comments/'.self::COMMENT.'/delete', self::coreError(404, 'not_found'));
        $this->actingAs($user)->post('/comments/'.self::COMMENT.'/delete', ['paste_id' => self::ID])->assertNotFound();
    }
}
