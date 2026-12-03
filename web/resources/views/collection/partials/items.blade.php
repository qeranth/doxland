@use('App\View\Format')
@php
    $staffView = ($staff ?? false) === true;
@endphp
<x-table :rows="count($items)" :caption="__('public.collections.items')" class="stack collection-items">
<thead>
<tr>
<th scope="col" class="shrink num">{{ __('public.collections.columns.position') }}</th>
<th scope="col">{{ __('public.collections.columns.title') }}</th>
<th scope="col" class="shrink">{{ __('public.collections.columns.author') }}</th>
<th scope="col" class="shrink">{{ __('public.collections.columns.kind') }}</th>
<th scope="col" class="shrink">{{ __('public.collections.columns.created') }}</th>
<th scope="col">{{ $manage ? __('public.collections.columns.actions') : __('public.collections.columns.note') }}</th>
</tr>
</thead>
<tbody>
@forelse ($items as $item)
@php
    $itemPaste = $item->paste;
    $itemHref = $itemPaste === null ? null : ($staffView ? route('admin.pastes.show', ['id' => $itemPaste->id]) : route('paste.show', ['id' => $itemPaste->id]));
@endphp
<tr>
<td class="num" data-label="{{ __('public.collections.columns.position') }}"><span class="v">{{ Format::number($item->position) }}</span></td>
<td data-label="{{ __('public.collections.columns.title') }}"><span class="v">@if ($itemPaste !== null)<span class="cell"><a class="clip" dir="auto" href="{{ $itemHref }}" title="{{ Format::title($itemPaste) }}"><bdi>{{ Format::title($itemPaste) }}</bdi></a>@if ($itemPaste->visibility !== 'public')<span class="tag">[{{ __('public.visibility.'.$itemPaste->visibility) }}]</span>@endif @if ($itemPaste->status !== 'active')<span class="tag-danger">[{{ __('public.status.'.$itemPaste->status) }}]</span>@endif</span>@else<span class="meta">{{ __('public.collections.unavailable') }}</span> <code class="meta">{{ $item->pasteId }}</code>@endif</span></td>
<td class="nowrap" data-label="{{ __('public.collections.columns.author') }}"><span class="v">@if ($itemPaste === null)<span class="meta">-</span>@elseif ($itemPaste->ownerName !== null)<x-name :user="$itemPaste->ownerRef ?? null" :name="$itemPaste->ownerName" :rank="$itemPaste->ownerRank" />@else<span class="meta">{{ __('public.anonymous') }}</span>@endif</span></td>
<td class="nowrap" data-label="{{ __('public.collections.columns.kind') }}"><span class="v"><x-paste-kind :paste="$itemPaste" /></span></td>
<td class="nowrap" data-label="{{ __('public.collections.columns.created') }}"><span class="v">@if ($itemPaste !== null)<time datetime="{{ Format::iso($itemPaste->createdAt) }}" title="{{ Format::timeUtc($itemPaste->createdAt) }}">{{ Format::compactDate($itemPaste->createdAt) }}</time>@else<span class="meta">-</span>@endif</span></td>
@if ($manage)
<td data-label="{{ __('public.collections.columns.actions') }}"><div class="v">
@if ($item->note !== '')
<p class="meta" dir="auto" data-user-content><bdi>{{ $item->note }}</bdi></p>
@endif
<div class="row-acts">
@if (! $loop->first || $page > 1)
<form method="post" action="{{ route('account.collections.items.move', ['id' => $collection->id, 'paste' => $item->pasteId]) }}">@csrf<input type="hidden" name="direction" value="up"><button type="submit" class="linkish" aria-label="{{ __('public.collections.up_label', ['position' => Format::number($item->position)]) }}">[&nbsp;{{ __('public.collections.up') }}&nbsp;]</button></form>
@endif
@if (! $loop->last || $page < $pages)
<form method="post" action="{{ route('account.collections.items.move', ['id' => $collection->id, 'paste' => $item->pasteId]) }}">@csrf<input type="hidden" name="direction" value="down"><button type="submit" class="linkish" aria-label="{{ __('public.collections.down_label', ['position' => Format::number($item->position)]) }}">[&nbsp;{{ __('public.collections.down') }}&nbsp;]</button></form>
@endif
<form method="post" action="{{ route('account.collections.items.move', ['id' => $collection->id, 'paste' => $item->pasteId]) }}" class="inline-act">@csrf<input type="number" name="position" class="pos-input" min="1" max="{{ max(1, $collection->items) }}" step="1" required inputmode="numeric" aria-label="{{ __('public.collections.position_label', ['position' => Format::number($item->position)]) }}"><button type="submit" class="linkish">[&nbsp;{{ __('public.collections.move') }}&nbsp;]</button></form>
<form method="post" action="{{ route('account.collections.items.remove', ['id' => $collection->id, 'paste' => $item->pasteId]) }}">@csrf<button type="submit" class="linkish danger" data-confirm="{{ __('public.collections.remove_confirm') }}">[&nbsp;{{ __('public.collections.remove') }}&nbsp;]</button></form>
</div>
</div></td>
@else
<td data-label="{{ __('public.collections.columns.note') }}"><span class="v">@if ($item->note === '')<span class="meta">-</span>@else<span dir="auto" data-user-content><bdi>{{ $item->note }}</bdi></span>@endif</span></td>
@endif
</tr>
@empty
<tr><td colspan="6" class="empty">{{ __('public.collections.empty') }}</td></tr>
@endforelse
</tbody>
</x-table>
