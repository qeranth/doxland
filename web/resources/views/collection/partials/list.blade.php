@use('App\View\Format')
@php
    $listMode = ($staff ?? false) === true ? 'staff' : (($owned ?? false) === true ? 'owned' : 'public');
@endphp
<x-table :rows="count($collections)" :caption="__('public.collections.title')" class="stack collection-list">
<thead>
<tr>
<th scope="col">{{ __('public.collections.columns.title') }}</th>
@if ($listMode === 'staff')
<th scope="col" class="shrink">{{ __('public.collections.columns.owner') }}</th>
@endif
<th scope="col" class="shrink">{{ __('public.collections.columns.visibility') }}</th>
<th scope="col" class="shrink num">{{ __('public.collections.columns.items') }}</th>
<th scope="col" class="shrink">{{ __('public.collections.columns.updated') }}</th>
</tr>
</thead>
<tbody>
@forelse ($collections as $collection)
@php
    $listHref = match ($listMode) {
        'staff' => route('admin.collections.show', ['id' => $collection->id]),
        'owned' => route('account.collections.show', ['id' => $collection->id]),
        default => route('collection.show', ['id' => $collection->id]),
    };
@endphp
<tr>
<td data-label="{{ __('public.collections.columns.title') }}"><span class="v"><span class="cell"><a class="clip" dir="auto" href="{{ $listHref }}" data-prefetch title="{{ Format::cleanTitle($collection->title) }}"><bdi>{{ Format::cleanTitle($collection->title) }}</bdi></a>@if ($collection->status === 'hidden')<span class="tag-danger">[{{ __('public.collections.status_hidden') }}]</span>@endif</span></span></td>
@if ($listMode === 'staff')
<td class="nowrap" data-label="{{ __('public.collections.columns.owner') }}"><span class="v">@if ($collection->ownerName !== null)<x-name :user="$collection->ownerRef ?? null" :name="$collection->ownerName" :rank="$collection->ownerRank" context="admin" />@else<span class="meta">-</span>@endif</span></td>
@endif
<td class="nowrap" data-label="{{ __('public.collections.columns.visibility') }}"><span class="v">{{ __('public.visibility.'.$collection->visibility) }}</span></td>
<td class="num" data-label="{{ __('public.collections.columns.items') }}"><span class="v">{{ Format::number($collection->items) }}</span></td>
<td class="nowrap" data-label="{{ __('public.collections.columns.updated') }}"><span class="v"><time datetime="{{ Format::iso($collection->updatedAt) }}" title="{{ Format::timeUtc($collection->updatedAt) }}">{{ Format::time($collection->updatedAt) }}</time></span></td>
</tr>
@empty
<tr><td colspan="{{ $listMode === 'staff' ? 5 : 4 }}" class="empty">{{ $empty ?? __('public.collections.none') }}</td></tr>
@endforelse
</tbody>
</x-table>
