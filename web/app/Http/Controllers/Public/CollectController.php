<?php

declare(strict_types=1);

namespace App\Http\Controllers\Public;

use App\Core\Actor;
use App\Core\CollectionApi;
use App\Core\CoreClient;
use App\Core\CoreFailure;
use App\Core\CoreResponse;
use App\Core\CoreUnavailable;
use App\Core\Data\Collection;
use App\Core\Data\Json;
use App\Core\Data\PasteMeta;
use App\Core\Data\Viewer;
use App\Http\Controllers\Controller;
use App\Support\FormClaim;
use App\Support\FormTokens;
use App\Support\TextField;
use App\View\Text;
use Illuminate\Http\RedirectResponse;
use Illuminate\Http\Request;
use Illuminate\Http\Response;

final class CollectController extends Controller
{
    public function __construct(
        private readonly CoreClient $core,
        private readonly CollectionApi $collections,
        private readonly FormTokens $tokens,
    ) {}

    public function show(Request $request, string $id): Response
    {
        return $this->form($request, $id, ['title' => '', 'visibility' => 'private', 'note' => ''], [], 200);
    }

    public function store(Request $request, string $id): RedirectResponse
    {
        $actor = Actor::fromRequest($request);
        $note = TextField::line($request->request->get('note'), 0, Collection::NOTE_MAX);
        if (! $note->ok()) {
            return $this->back($request, $id, 'error', Text::get('public.collect.note_invalid', ['max' => Collection::NOTE_MAX]));
        }
        $target = $request->request->get('collection_id');
        if ($target !== null) {
            if (! is_string($target) || preg_match(Json::PASTE_ID, $target) !== 1) {
                throw CoreFailure::notFound();
            }

            return $this->added($request, $id, $this->collections->add($actor, $target, $id, (string) $note->value));
        }

        return $this->createWith($request, $id, (string) $note->value, $actor);
    }

    /** @return array<string, list<string>> */
    public static function codes(CoreResponse $response): array
    {
        $code = $response->errorCode();

        return match (true) {
            $response->status === 409 && in_array($code, ['duplicate', 'not_collectable', 'limit_reached'], true) => ['_form' => [(string) $code]],
            $response->status === 422 => $response->fieldErrors() === [] ? ['_form' => ['invalid']] : $response->fieldErrors(),
            $response->status === 429 => ['_form' => ['rate_limited']],
            $response->status === 403 && $code === 'banned' => ['_form' => ['banned']],
            $response->status === 403 => ['_form' => ['forbidden']],
            $response->status === 404 => ['_form' => ['not_found']],
            default => throw CoreFailure::from($response),
        };
    }

    private function createWith(Request $request, string $id, string $note, Actor $actor): RedirectResponse
    {
        $session = $request->session();
        $title = TextField::line($request->request->get('title'), 1, Collection::TITLE_MAX);
        $visibility = $request->request->get('visibility');
        $token = $request->request->get(FormTokens::FIELD);
        if (! $title->ok() || ! is_string($visibility) || ! in_array($visibility, Collection::VISIBILITIES, true)) {
            $this->tokens->discard('collection', $token);

            return $this->back($request, $id, 'error', Text::get('public.collect.title_invalid', ['max' => Collection::TITLE_MAX]));
        }
        $claim = $this->tokens->claim('collection', $token);
        if ($claim->status === FormClaim::DONE) {
            return $this->back($request, $id, 'info', Text::get('validation.forms.collection_already_created'));
        }
        if (! $claim->isAcquired()) {
            return $this->back($request, $id, 'error', Text::get('validation.codes.'.($claim->status === FormClaim::PENDING ? 'submission_pending' : 'form_expired')));
        }
        try {
            $response = $this->collections->create($actor, (string) $title->value, '', $visibility);
        } catch (CoreUnavailable $exception) {
            $this->tokens->release($claim, true);

            throw $exception;
        }
        if ($response->status !== 201) {
            $this->tokens->release($claim, false);

            return $this->back($request, $id, 'error', self::message($response));
        }
        $collection = CollectionApi::created($response);
        $this->tokens->complete($claim, $collection->id);

        return $this->added($request, $id, $this->collections->add($actor, $collection->id, $id, $note));
    }

    private function added(Request $request, string $id, CoreResponse $response): RedirectResponse
    {
        if ($response->status === 201) {
            if (CollectionApi::item($response)->pasteId !== $id) {
                throw CoreUnavailable::malformed('item');
            }

            return $this->back($request, $id, 'ok', Text::get('public.collect.added'));
        }

        return $this->back($request, $id, 'error', self::message($response));
    }

    public static function message(CoreResponse $response): string
    {
        return match (self::codes($response)['_form'][0] ?? 'invalid') {
            'duplicate' => Text::get('public.collect.duplicate'),
            'not_collectable' => Text::get('public.collect.not_collectable'),
            'limit_reached' => Text::get('public.collect.limit'),
            'rate_limited' => Text::get('public.errors.rate_limited', ['seconds' => max(1, $response->retryAfter() ?? 60)]),
            'banned' => Text::get('public.errors.banned'),
            'forbidden' => Text::get('public.collect.forbidden'),
            'not_found' => Text::get('public.collect.not_found'),
            default => Text::get('public.collect.invalid'),
        };
    }

    /**
     * @param  array{title: string, visibility: string, note: string}  $values
     * @param  array<string, list<string>>  $errors
     */
    private function form(Request $request, string $id, array $values, array $errors, int $status): Response
    {
        $actor = Actor::fromRequest($request);
        [$paste, $viewer] = $this->meta($id, $actor);
        if (! $viewer->canCollect) {
            throw CoreFailure::conflict('not_collectable');
        }
        $page = $this->collections->own($actor, null, $id, CollectionApi::PICKER_SIZE);

        return response()->view('paste.collect', [
            'paste' => $paste,
            'collections' => $page->items,
            'more' => $page->next !== null,
            'formToken' => $this->tokens->issue('collection'),
            'values' => $values,
            'fieldErrors' => $errors,
            'visibilities' => Collection::VISIBILITIES,
            'atLimit' => count($page->items) >= Collection::MAX_PER_USER,
            'noindex' => true,
        ], $status);
    }

    /** @return array{0: PasteMeta, 1: Viewer} */
    private function meta(string $id, Actor $actor): array
    {
        $response = $this->core->get('/pastes/'.$id.'/meta', [], $actor);
        if (! $response->ok()) {
            throw CoreFailure::from($response);
        }

        return [RevisionController::paste($response, $id), Viewer::fromArray(Json::object($response->json, 'viewer'))];
    }

    private function back(Request $request, string $id, string $type, string $text): RedirectResponse
    {
        $request->session()->flash('notice', ['type' => $type, 'text' => $text]);

        return redirect()->route('paste.show', ['id' => $id], 303);
    }
}
