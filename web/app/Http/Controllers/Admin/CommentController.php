<?php

declare(strict_types=1);

namespace App\Http\Controllers\Admin;

use App\Auth\FormInput;
use App\Auth\Text;
use App\Core\CoreFailure;
use App\Core\Data\Comment;
use App\Core\Data\Json;
use Illuminate\Http\RedirectResponse;
use Illuminate\Http\Request;

final class CommentController extends AdminController
{
    public function moderate(Request $request, string $uuid, string $action): RedirectResponse
    {
        $pasteId = FormInput::string($request, 'paste_id', 12);
        if ($pasteId === null || preg_match(Json::PASTE_ID, $pasteId) !== 1) {
            abort(404);
        }
        $reason = FormInput::confirmed($request) ? $this->reason($request) : null;
        if ($reason === null) {
            return $this->fail('admin.pastes.show', ['id' => $pasteId], Text::get('admin.errors.reason_and_confirm'));
        }
        $response = $this->moderation->commentAction($this->actor($request), $uuid, $action, $reason);
        if ($response->status === 200) {
            $comment = Comment::fromArray(Json::object($response->json, 'comment'));
            $this->record($request, 'comment.'.$action, 'comment', $uuid, ['paste_id' => $comment->pasteId, 'reason' => $reason]);

            return $this->done($request, 'admin.pastes.show', ['id' => $comment->pasteId], Text::get('admin.actions.done.comment.'.$action));
        }
        if ($response->status === 404 || $response->status === 409) {
            return $this->fail('admin.pastes.show', ['id' => $pasteId], Text::get('admin.errors.comment_unavailable'));
        }

        throw CoreFailure::from($response);
    }
}
