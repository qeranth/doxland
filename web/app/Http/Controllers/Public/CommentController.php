<?php

declare(strict_types=1);

namespace App\Http\Controllers\Public;

use App\Core\Actor;
use App\Core\CoreClient;
use App\Core\CoreFailure;
use App\Core\CoreUnavailable;
use App\Core\Data\Comment;
use App\Core\Data\Json;
use App\Http\Controllers\Controller;
use App\Support\FormClaim;
use App\Support\FormTokens;
use App\Support\TextField;
use App\View\Text;
use Illuminate\Http\RedirectResponse;
use Illuminate\Http\Request;

final class CommentController extends Controller
{
    public const BODY_MAX_CHARS = 2000;

    public function __construct(
        private readonly CoreClient $core,
        private readonly FormTokens $tokens,
    ) {}

    public function store(Request $request, string $id): RedirectResponse
    {
        $session = $request->session();
        $body = $request->request->get('body');
        $encrypted = $request->request->get('encrypted') === '1';
        $token = $request->request->get(FormTokens::FIELD);
        $parent = $request->request->get('parent_id');
        if ($parent === '') {
            $parent = null;
        }
        if ($parent !== null && (! is_string($parent) || preg_match(Json::UUID, $parent) !== 1)) {
            return $this->back($id, $this->message('reply_invalid'), '', null);
        }
        if ($encrypted) {
            $text = is_string($body) ? $body : '';
            $draft = '';
            if (! is_string($token) || $this->tokens->check('comment', $token) === null) {
                return $this->back($id, Text::get('validation.codes.form_expired'), '', $parent);
            }
            if (preg_match(Comment::ENVELOPE, $text) !== 1) {
                $this->tokens->discard('comment', $token);

                return $this->back($id, $this->message('comment_envelope_invalid'), '', $parent);
            }
        } else {
            $field = TextField::block($body, 1, self::BODY_MAX_CHARS);
            $text = $field->value ?? (is_string($body) && mb_check_encoding($body, 'UTF-8') ? trim(str_replace("\r\n", "\n", $body)) : '');
            $draft = mb_substr($text, 0, self::BODY_MAX_CHARS);
            if (! is_string($token) || $this->tokens->check('comment', $token) === null) {
                return $this->back($id, Text::get('validation.codes.form_expired'), $draft, $parent);
            }
            if (! $field->ok()) {
                $this->tokens->discard('comment', $token);

                return $this->back($id, $this->message(match ($field->error) {
                    'required' => 'comment_required',
                    'too_long' => 'comment_too_long',
                    default => 'comment_invalid',
                }), $field->error === 'required' ? '' : $draft, $parent);
            }
        }

        $claim = $this->tokens->claim('comment', $token);
        if ($claim->status === FormClaim::DONE || $claim->status === FormClaim::PENDING) {
            $session->flash('notice', ['type' => 'info', 'text' => Text::get('validation.forms.comment_already_posted')]);
            $anchor = $claim->result !== null && preg_match(Json::UUID, $claim->result) === 1 ? '#c-'.$claim->result : '#comments';

            return redirect()->to(route('paste.show', ['id' => $id]).$anchor, 303);
        }
        if (! $claim->isAcquired()) {
            return $this->back($id, Text::get('validation.codes.form_expired'), $draft, $parent);
        }

        try {
            $response = $this->core->post('/pastes/'.$id.'/comments', ['body' => $text, 'parent_id' => $parent], Actor::fromRequest($request));
        } catch (CoreUnavailable $exception) {
            $this->tokens->release($claim, true);

            throw $exception;
        }
        if ($response->status === 201) {
            $comment = Comment::fromArray(Json::object($response->json, 'comment'));
            if ($comment->pasteId !== $id || ($comment->encrypted() && preg_match(Comment::ENVELOPE, $text) !== 1)
                || ($parent === null) !== ($comment->depth === 0)) {
                $this->tokens->release($claim, false);

                throw CoreUnavailable::malformed('comment');
            }
            $this->tokens->complete($claim, $comment->id);
            $session->flash('notice', ['type' => 'ok', 'text' => Text::get('public.comments.added')]);

            return redirect()->to(route('paste.show', ['id' => $id]).'#c-'.$comment->id, 303);
        }
        $this->tokens->release($claim, false);

        $code = $response->errorCode();

        $fields = $response->fieldErrors()['body'] ?? [];

        return match (true) {
            $response->status === 422 && isset($response->fieldErrors()['parent_id']) => $this->back($id, $this->message('reply_invalid'), $draft, $parent),
            $response->status === 403 && $code === 'blocked' => $this->back($id, Text::get('common.errors.codes.blocked'), '', $parent),
            $response->status === 409 && $code === 'legacy_read_only' => $this->back($id, Text::get('common.errors.codes.legacy_read_only'), '', $parent),
            $response->status === 409 && $code === 'comments_disabled' => $this->back($id, $this->message('comments_disabled'), '', $parent),
            $response->status === 409 && $code === 'limit_reached' => $this->back($id, $this->message('comment_limit'), $draft, $parent),
            $response->status === 403 && $code === 'banned' => $this->back($id, $this->message('banned'), '', $parent),
            $response->status === 422 && in_array('encrypted_comment_required', $fields, true) => $this->back($id, $this->message('comment_encryption_required'), '', $parent),
            $response->status === 422 && in_array('envelope_revision', $fields, true) => $this->back($id, $this->message('comment_revision_changed'), '', $parent),
            $response->status === 422 && $encrypted => $this->back($id, $this->message('comment_envelope_invalid'), '', $parent),
            $response->status === 422 => $this->back($id, $this->message('comment_invalid'), $draft, $parent),
            $response->status === 429 => $this->back($id, $this->message('rate_limited', max(1, $response->retryAfter() ?? 60)), $draft, $parent),
            default => throw CoreFailure::from($response),
        };
    }

    public function destroy(Request $request, string $uuid): RedirectResponse
    {
        $pasteId = $request->request->get('paste_id');
        if (! is_string($pasteId) || preg_match('/\A[0-9A-Za-z]{12}\z/', $pasteId) !== 1) {
            throw CoreFailure::notFound();
        }
        $response = $this->core->post('/comments/'.$uuid.'/delete', [], Actor::fromRequest($request));
        if (! $response->ok()) {
            throw CoreFailure::from($response);
        }
        $request->session()->flash('notice', ['type' => 'ok', 'text' => Text::get('public.comments.deleted')]);

        return redirect()->route('paste.show', ['id' => $pasteId], 303);
    }

    private function message(string $code, int $retryAfter = 0): string
    {
        return Text::get('public.errors.'.$code, ['seconds' => $retryAfter, 'max' => self::BODY_MAX_CHARS]);
    }

    private function back(string $id, string $message, string $body, ?string $replyTo): RedirectResponse
    {
        $redirect = redirect()->to(route('paste.show', ['id' => $id]).($replyTo === null ? '#comments' : '#c-'.$replyTo), 303)
            ->withErrors(['body' => $message])
            ->with('comment_draft', $body);

        return $replyTo === null ? $redirect : $redirect->with('reply_to', $replyTo);
    }
}
