@use('App\View\Format')
@if ($revisions !== [])
<x-table :rows="count($revisions)" :caption="__('admin.revisions.title')" class="stack audit">
<thead>
<tr>
<th scope="col" class="shrink num">{{ __('admin.revisions.columns.revision') }}</th>
<th scope="col" class="shrink">{{ __('admin.revisions.columns.created') }}</th>
<th scope="col">{{ __('admin.revisions.columns.title') }}</th>
<th scope="col" class="shrink num">{{ __('admin.revisions.columns.size') }}</th>
<th scope="col" class="shrink">{{ __('admin.revisions.columns.changes') }}</th>
<th scope="col" class="shrink">{{ __('admin.revisions.columns.blob') }}</th>
</tr>
</thead>
@foreach ($revisions as $revision)
@php($gone = $revision->removed !== null)
<tbody>
<tr>
<td class="num" data-label="{{ __('admin.revisions.columns.revision') }}"><span class="v">{{ Format::number($revision->revision) }}@if ($revision->current) <span class="tag">[{{ __('admin.revisions.current') }}]</span>@endif</span></td>
<td class="nowrap" data-label="{{ __('admin.revisions.columns.created') }}"><span class="v"><time datetime="{{ Format::iso($revision->createdAt) }}">{{ Format::time($revision->createdAt) }}</time></span></td>
<td data-label="{{ __('admin.revisions.columns.title') }}"><span class="v">@if ($gone)<span class="removed-note">{{ Format::rich('admin.revisions.removed_by.'.($revision->removed->by === 'staff' ? 'staff' : 'owner'), ['when' => Format::timeTag($revision->removed->at)]) }}</span>@else<span class="clip" dir="auto" title="{{ Format::cleanTitle($revision->title) }}"><bdi>{{ Format::cleanTitle($revision->title) }}</bdi></span>@if ($revision->message !== '') <span class="meta">· <bdi dir="auto">{{ $revision->message }}</bdi></span>@endif @endif</span></td>
<td class="num" data-label="{{ __('admin.revisions.columns.size') }}"><span class="v">@if ($gone)<span class="meta">-</span>@else<bdi>{{ Format::size($revision->sizeBytes) }}</bdi>@endif</span></td>
<td data-label="{{ __('admin.revisions.columns.changes') }}"><span class="v changes">@forelse ($revision->changes as $change)<span class="tag">[{{ __('public.history.changes.'.(in_array($change, ['created', 'title', 'content', 'syntax', 'display', 'visibility', 'expiry'], true) ? $change : 'content')) }}]</span>@empty<span class="meta">-</span>@endforelse</span></td>
<td class="nowrap" data-label="{{ __('admin.revisions.columns.blob') }}"><span class="v">@if ($revision->blobHash !== null)<code class="clip" dir="ltr" title="{{ $revision->blobHash }}">{{ substr($revision->blobHash, 0, 12) }}</code>@else<span class="meta">-</span>@endif</span></td>
</tr>
@if ($open && ! $gone && ! $revision->current)
<tr class="sub">
<td colspan="6"><form method="post" action="{{ route('admin.pastes.revisions.remove', ['id' => $paste->id, 'n' => $revision->revision]) }}" class="inline-act">
@csrf
<button type="submit" class="sr-only" disabled tabindex="-1" aria-hidden="true"></button>
<input type="text" name="reason" required maxlength="500" autocomplete="off" aria-label="{{ __('admin.revisions.reason_label', ['revision' => Format::number($revision->revision)]) }}" placeholder="{{ __('admin.common.reason') }}">
<label class="check"><input type="checkbox" name="confirm" value="1" required>{{ __('admin.common.confirm_short') }}</label>
<x-button danger data-confirm="{{ __('admin.revisions.remove_confirm', ['revision' => Format::number($revision->revision), 'id' => $paste->id]) }}">{{ __('admin.revisions.remove') }}</x-button>
</form></td>
</tr>
@endif
</tbody>
@endforeach
</x-table>
<p class="hint">{{ __('admin.revisions.hint') }}</p>
@else
<p class="empty-box">{{ __('admin.revisions.none') }}</p>
@endif
