<?php

declare(strict_types=1);

namespace App\Http\Controllers\Account;

use App\Auth\FormInput;
use App\Auth\Text;
use App\Core\Actor;
use App\Core\CollectionApi;
use App\Core\CoreFailure;
use App\Core\CoreResponse;
use App\Core\CoreUnavailable;
use App\Core\Data\Collection;
use App\Http\Controllers\Controller;
use App\Http\Controllers\Public\CollectController;
use App\Http\Controllers\Public\CollectionController as PublicCollectionController;
use App\Http\Middleware\SecurityHeaders;
use App\Support\FormClaim;
use App\Support\FormTokens;
use App\Support\Nav\Nav;
use App\Support\SiteUrl;
use App\Support\TextField;
use App\View\JsonScript;
use Illuminate\Http\RedirectResponse;
use Illuminate\Http\Request;
use Illuminate\View\View;

final class CollectionController extends Controller
{
    public const DRAFT = 'collection_draft';

    public function __construct(
        private readonly CollectionApi $collections,
        private readonly FormTokens $tokens,
    ) {}

    public function index(Request $request, ?string $cursor = null): View
    {
        $page = $this->collections->own(Actor::fromRequest($request), $cursor);

        return view('account.collections.index', [
            'collections' => $page->items,
            'next' => $page->next === null ? null : route('account.collections.after', ['cursor' => $page->next]),
            'first' => $cursor === null,
            'max' => Collection::MAX_PER_USER,
        ]);
    }

    public function create(Request $request): View
    {
        return view('account.collections.new', [
            'formToken' => $this->tokens->issue('collection'),
            'visibilities' => Collection::VISIBILITIES,
            'values' => self::draftValues($request->session()->get(self::DRAFT)),
        ]);
    }

    public function store(Request $request): RedirectResponse
    {
        $session = $request->session();
        $input = self::metadata($request);
        $token = $request->request->get(FormTokens::FIELD);
        if ($input['errors'] !== []) {
            $this->tokens->discard('collection', $token);

            return $this->failed('account.collections.new', [], $input['errors'], $input['draft']);
        }
        $claim = $this->tokens->claim('collection', $token);
        if ($claim->status === FormClaim::DONE && preg_match('/\A[0-9A-Za-z]{12}\z/', (string) $claim->result) === 1) {
            $session->flash('notice', ['type' => 'info', 'text' => Text::get('validation.forms.collection_already_created')]);

            return redirect()->route('account.collections.show', ['id' => (string) $claim->result], 303);
        }
        if (! $claim->isAcquired()) {
            $code = $claim->status === FormClaim::PENDING ? 'submission_pending' : 'form_expired';

            return $this->failed('account.collections.new', [], ['collection' => Text::get('validation.codes.'.$code)], $input['draft']);
        }
        try {
            $response = $this->collections->create(Actor::fromRequest($request), $input['title'], $input['description'], $input['visibility']);
        } catch (CoreUnavailable $exception) {
            $this->tokens->release($claim, true);

            throw $exception;
        }
        if ($response->status !== 201) {
            $this->tokens->release($claim, false);

            return $this->failed('account.collections.new', [], ['collection' => self::error($response)], $input['draft']);
        }
        $collection = CollectionApi::created($response);
        $this->tokens->complete($claim, $collection->id);
        $session->flash('notice', ['type' => 'ok', 'text' => Text::get('account.collections.created')]);

        return redirect()->route('account.collections.show', ['id' => $collection->id], 303);
    }

    public function show(Request $request, string $id, ?string $n = null): View
    {
        $page = $n === null ? 1 : PublicCollectionController::pageNumber($n);
        $collection = $this->collections->page(Actor::fromRequest($request), $id, $page);
        if (! $collection->viewer->isOwner) {
            throw CoreFailure::notFound();
        }
        $vaults = [];
        foreach ($collection->items as $item) {
            if ($item->paste?->e2eRoot !== null) {
                $vaults[] = ['paste' => $item->paste->id, 'root' => $item->paste->e2eRoot, 'entry' => $item->paste->vaultEntry, 'version' => $item->paste->vaultVersion];
            }
        }
        if ($vaults !== []) {
            SecurityHeaders::allowCryptoWorker($request);
        }
        Nav::classify($request, 'protected');

        return view('account.collections.show', [
            'vaults' => $vaults === [] ? null : JsonScript::encode($vaults),
            'page' => $collection,
            'collection' => $collection->collection,
            'items' => $collection->items,
            'pages' => $collection->pages,
            'visibilities' => Collection::VISIBILITIES,
            'previous' => $page > 1 ? self::pageUrl($id, $page - 1) : null,
            'next' => $page < $collection->pages ? self::pageUrl($id, $page + 1) : null,
            'values' => self::draftValues($request->session()->get(self::DRAFT), $collection->collection),
            'maxItems' => Collection::MAX_ITEMS,
        ]);
    }

    public function update(Request $request, string $id): RedirectResponse
    {
        $input = self::metadata($request);
        if ($input['errors'] !== []) {
            return $this->failed('account.collections.show', ['id' => $id], $input['errors'], $input['draft']);
        }
        $response = $this->collections->update(Actor::fromRequest($request), $id, $input['title'], $input['description'], $input['visibility']);
        if ($response->status !== 200) {
            if ($response->status === 404) {
                throw CoreFailure::notFound();
            }

            return $this->failed('account.collections.show', ['id' => $id], ['collection' => self::error($response)], $input['draft']);
        }
        if (CollectionApi::created($response)->id !== $id) {
            throw CoreUnavailable::malformed('collection');
        }

        return $this->done($request, $id, Text::get('account.collections.updated'));
    }

    public function add(Request $request, string $id): RedirectResponse
    {
        $pasteId = self::pasteReference(FormInput::string($request, 'paste', 4096));
        $note = TextField::line($request->request->get('note'), 0, Collection::NOTE_MAX);
        if ($pasteId === null) {
            return $this->failed('account.collections.show', ['id' => $id], ['item' => Text::get('account.collections.paste_invalid')], []);
        }
        if (! $note->ok()) {
            return $this->failed('account.collections.show', ['id' => $id], ['item' => Text::get('account.collections.note_invalid', ['max' => Collection::NOTE_MAX])], []);
        }
        $response = $this->collections->add(Actor::fromRequest($request), $id, $pasteId, (string) $note->value);
        if ($response->status === 201) {
            if (CollectionApi::item($response)->pasteId !== $pasteId) {
                throw CoreUnavailable::malformed('item');
            }

            return $this->done($request, $id, Text::get('account.collections.item_added'));
        }
        $message = $response->status === 404 ? Text::get('account.collections.paste_not_found') : self::error($response);

        return $this->failed('account.collections.show', ['id' => $id], ['item' => $message], []);
    }

    public function move(Request $request, string $id, string $paste): RedirectResponse
    {
        $position = self::targetPosition($request);
        if ($position === null) {
            return $this->failed('account.collections.show', ['id' => $id], ['item' => Text::get('account.collections.position_invalid', ['max' => Collection::MAX_ITEMS])], []);
        }
        $response = $this->collections->move(Actor::fromRequest($request), $id, $paste, $position);
        if ($response->status === 204) {
            return $this->done($request, $id, Text::get('account.collections.item_moved'));
        }
        $message = $response->status === 422
            ? Text::get('account.collections.position_invalid', ['max' => Collection::MAX_ITEMS])
            : self::error($response);

        return $this->failed('account.collections.show', ['id' => $id], ['item' => $message], []);
    }

    public function remove(Request $request, string $id, string $paste): RedirectResponse
    {
        $response = $this->collections->remove(Actor::fromRequest($request), $id, $paste);
        if ($response->status === 204) {
            return $this->done($request, $id, Text::get('account.collections.item_removed'));
        }

        return $this->failed('account.collections.show', ['id' => $id], ['item' => self::error($response)], []);
    }

    public function destroy(Request $request, string $id): RedirectResponse
    {
        if (! FormInput::confirmed($request)) {
            return $this->failed('account.collections.show', ['id' => $id], ['delete' => Text::get('account.collections.confirm_required')], []);
        }
        $response = $this->collections->delete(Actor::fromRequest($request), $id);
        if ($response->status !== 204) {
            if ($response->status === 404) {
                throw CoreFailure::notFound();
            }

            return $this->failed('account.collections.show', ['id' => $id], ['delete' => self::error($response)], []);
        }
        $request->session()->flash('notice', ['type' => 'ok', 'text' => Text::get('account.collections.deleted')]);

        return redirect()->route('account.collections', [], 303);
    }

    public static function pasteReference(?string $input): ?string
    {
        if ($input === null) {
            return null;
        }
        $input = trim($input);
        if (preg_match('/\A[0-9A-Za-z]{12}\z/', $input) === 1) {
            return $input;
        }
        $hash = mb_strpos($input, '#');
        if ($hash !== false) {
            $input = mb_substr($input, 0, $hash);
        }
        $prefix = SiteUrl::base().'/p/';
        if (! str_starts_with($input, $prefix)) {
            return null;
        }
        $id = mb_substr($input, mb_strlen($prefix));

        return preg_match('/\A[0-9A-Za-z]{12}\z/', $id) === 1 ? $id : null;
    }

    public static function error(CoreResponse $response): string
    {
        $code = CollectController::codes($response)['_form'][0] ?? 'invalid';

        return match ($code) {
            'limit_reached' => Text::get('account.collections.limit', ['max' => Collection::MAX_PER_USER, 'items' => Collection::MAX_ITEMS]),
            'not_found' => Text::get('account.collections.not_found'),
            'banned' => Text::get('public.errors.banned'),
            'forbidden' => Text::get('account.collections.forbidden'),
            'duplicate' => Text::get('public.collect.duplicate'),
            'not_collectable' => Text::get('public.collect.not_collectable'),
            'rate_limited' => Text::get('public.errors.rate_limited', ['seconds' => max(1, $response->retryAfter() ?? 60)]),
            default => Text::get('public.collect.invalid'),
        };
    }

    /**
     * @return array{title: string, description: string, visibility: string, errors: array<string, string>, draft: array<string, string>}
     */
    private static function metadata(Request $request): array
    {
        $title = TextField::line($request->request->get('title'), 1, Collection::TITLE_MAX);
        $description = TextField::block($request->request->get('description'), 0, Collection::DESCRIPTION_MAX);
        $visibility = FormInput::choice($request, 'visibility', Collection::VISIBILITIES);
        $errors = [];
        if (! $title->ok()) {
            $errors['title'] = Text::get('account.collections.title_invalid', ['max' => Collection::TITLE_MAX]);
        }
        if (! $description->ok()) {
            $errors['description'] = Text::get('account.collections.description_invalid', ['max' => Collection::DESCRIPTION_MAX]);
        }
        if ($visibility === null) {
            $errors['visibility'] = Text::get('account.collections.visibility_invalid');
        }
        $rawTitle = $request->request->get('title');
        $rawDescription = $request->request->get('description');

        return [
            'title' => (string) $title->value,
            'description' => (string) $description->value,
            'visibility' => $visibility ?? 'private',
            'errors' => $errors,
            'draft' => [
                'title' => is_string($rawTitle) && mb_check_encoding($rawTitle, 'UTF-8') ? mb_substr($rawTitle, 0, Collection::TITLE_MAX) : '',
                'description' => is_string($rawDescription) && mb_check_encoding($rawDescription, 'UTF-8') ? mb_substr(str_replace("\r\n", "\n", $rawDescription), 0, Collection::DESCRIPTION_MAX) : '',
                'visibility' => $visibility ?? 'private',
            ],
        ];
    }

    /** @return array{title: string, description: string, visibility: string} */
    private static function draftValues(mixed $draft, ?Collection $current = null): array
    {
        $values = $current === null
            ? ['title' => '', 'description' => '', 'visibility' => 'public']
            : ['title' => $current->title, 'description' => $current->description, 'visibility' => $current->visibility];
        if (! is_array($draft)) {
            return $values;
        }
        foreach (['title' => Collection::TITLE_MAX, 'description' => Collection::DESCRIPTION_MAX] as $key => $max) {
            $value = $draft[$key] ?? null;
            if (is_string($value) && mb_strlen($value) <= $max) {
                $values[$key] = $value;
            }
        }
        $visibility = $draft['visibility'] ?? null;
        if (is_string($visibility) && in_array($visibility, Collection::VISIBILITIES, true)) {
            $values['visibility'] = $visibility;
        }

        return $values;
    }

    private static function targetPosition(Request $request): ?int
    {
        $position = FormInput::string($request, 'position', 8);
        if ($position !== null && $position !== '') {
            return preg_match('/\A[1-9][0-9]{0,2}\z/', $position) === 1 && (int) $position <= Collection::MAX_ITEMS ? (int) $position : null;
        }
        $direction = FormInput::choice($request, 'direction', ['up', 'down']);
        $current = FormInput::string($request, 'current', 8);
        if ($direction === null || $current === null || preg_match('/\A[1-9][0-9]{0,2}\z/', $current) !== 1 || (int) $current > Collection::MAX_ITEMS) {
            return null;
        }
        $target = (int) $current + ($direction === 'up' ? -1 : 1);

        return $target >= 1 && $target <= Collection::MAX_ITEMS ? $target : null;
    }

    private static function pageUrl(string $id, int $page): string
    {
        return $page === 1 ? route('account.collections.show', ['id' => $id]) : route('account.collections.page', ['id' => $id, 'n' => $page]);
    }

    private function done(Request $request, string $id, string $message): RedirectResponse
    {
        $request->session()->flash('notice', ['type' => 'ok', 'text' => $message]);

        return redirect()->route('account.collections.show', ['id' => $id], 303);
    }

    /**
     * @param  array<string, string>  $parameters
     * @param  array<string, string>  $errors
     * @param  array<string, string>  $draft
     */
    private function failed(string $route, array $parameters, array $errors, array $draft): RedirectResponse
    {
        $redirect = redirect()->route($route, $parameters, 303)->withErrors($errors);

        return $draft === [] ? $redirect : $redirect->with(self::DRAFT, $draft);
    }
}
