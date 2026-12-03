<?php

declare(strict_types=1);

namespace App\Http\Controllers\Admin;

use App\Auth\FormInput;
use App\Auth\Text;
use App\Core\CoreFailure;
use App\Core\CoreUnavailable;
use App\Core\Data\Json;
use App\Core\Data\Note;
use App\Models\User;
use App\Support\TextField;
use Illuminate\Http\RedirectResponse;
use Illuminate\Http\Request;

final class NoteController extends AdminController
{
    public function paste(Request $request, string $id): RedirectResponse
    {
        return $this->add($request, 'paste', $id, 'admin.pastes.show', ['id' => $id]);
    }

    public function user(Request $request, string $username): RedirectResponse
    {
        $user = User::query()->where('username', $username)->first();
        if (! $user instanceof User) {
            abort(404);
        }

        return $this->add($request, 'user', $user->id, 'admin.users.show', ['username' => $username]);
    }

    public function collection(Request $request, string $id): RedirectResponse
    {
        return $this->add($request, 'collection', $id, 'admin.collections.show', ['id' => $id]);
    }

    public function destroy(Request $request, string $uuid): RedirectResponse
    {
        $back = $this->target($request);
        $reason = FormInput::confirmed($request) ? $this->reason($request) : null;
        if ($reason === null) {
            return $this->fail($back[0], $back[1], Text::get('admin.errors.reason_and_confirm'));
        }
        $response = $this->moderation->deleteNote($this->actor($request), $uuid, $reason);
        if ($response->status === 204) {
            $this->record($request, 'note.delete', 'note', $uuid, ['reason' => $reason]);

            return $this->done($request, $back[0], $back[1], Text::get('admin.notes.deleted'));
        }
        if ($response->status === 404) {
            return $this->fail($back[0], $back[1], Text::get('admin.notes.not_found'));
        }

        throw CoreFailure::from($response);
    }

    /**
     * @param  'paste'|'user'|'collection'  $type
     * @param  array<string, string>  $parameters
     */
    private function add(Request $request, string $type, string $targetId, string $route, array $parameters): RedirectResponse
    {
        $body = TextField::block($request->request->get('body'), 1, Note::BODY_MAX);
        if (! $body->ok()) {
            return $this->fail($route, $parameters, Text::get('admin.notes.invalid', ['max' => Note::BODY_MAX]));
        }
        $response = $this->moderation->addNote($this->actor($request), $type, $targetId, (string) $body->value);
        if ($response->status === 201) {
            $note = Note::fromArray(Json::object($response->json, 'note'));
            if ($note->targetType !== $type || $note->targetId !== $targetId) {
                throw CoreUnavailable::malformed('note');
            }
            $this->record($request, 'note.add', 'note', $note->id, ['target_type' => $type, 'target_id' => $targetId]);

            return $this->done($request, $route, $parameters, Text::get('admin.notes.added'));
        }
        if ($response->status === 404) {
            return $this->fail($route, $parameters, Text::get('admin.notes.target_missing'));
        }
        if ($response->status === 422) {
            return $this->fail($route, $parameters, Text::get('admin.notes.invalid', ['max' => Note::BODY_MAX]));
        }

        throw CoreFailure::from($response);
    }

    /** @return array{0: string, 1: array<string, string>} */
    private function target(Request $request): array
    {
        $type = FormInput::choice($request, 'target_type', Note::TARGETS);
        $id = FormInput::string($request, 'target', 64);
        if ($type === 'paste' && $id !== null && preg_match(Json::PASTE_ID, $id) === 1) {
            return ['admin.pastes.show', ['id' => $id]];
        }
        if ($type === 'collection' && $id !== null && preg_match(Json::PASTE_ID, $id) === 1) {
            return ['admin.collections.show', ['id' => $id]];
        }
        if ($type === 'user' && $id !== null && preg_match(Json::USERNAME, $id) === 1) {
            return ['admin.users.show', ['username' => $id]];
        }

        return ['admin.dashboard', []];
    }
}
