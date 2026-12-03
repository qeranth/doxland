@use('App\View\Format')
@extends('layouts.site')

@section('title', __('admin.pastes.title').' - '.__('admin.title'))
@section('robots', 'noindex, nofollow')

@push('scripts')
@vite('resources/ts/entries/admin.ts')
@endpush

@section('content')
<div class="panel">
@include('admin.partials.head', ['section' => 'pastes'])
<h3>{{ __('admin.pastes.title') }} / {{ $status === null ? __('admin.common.all') : __('admin.pastes.statuses.'.$status) }}</h3>
@include('admin.partials.status-filter', [
    'current' => $status ?? 'all',
    'statuses' => [
        'all' => route('admin.pastes'),
        'active' => route('admin.pastes.status', ['status' => 'active']),
        'hidden' => route('admin.pastes.status', ['status' => 'hidden']),
        'removed' => route('admin.pastes.status', ['status' => 'removed']),
        'deleted' => route('admin.pastes.status', ['status' => 'deleted']),
    ],
    'labels' => ['all' => __('admin.common.all')] + (array) __('admin.pastes.statuses'),
])
@if ($pastes !== [])
<x-table :rows="count($pastes)" :caption="__('admin.pastes.title')" class="stack">
<thead>
<tr>
<th scope="col" class="c-pick"><span class="sr-only">{{ __('admin.bulk.select') }}</span></th>
<th scope="col" class="shrink">{{ __('admin.pastes.columns.id') }}</th>
<th scope="col">{{ __('admin.pastes.columns.title') }}</th>
<th scope="col" class="shrink">{{ __('admin.pastes.columns.kind') }}</th>
<th scope="col" class="shrink">{{ __('admin.pastes.columns.author') }}</th>
<th scope="col" class="shrink">{{ __('admin.pastes.columns.visibility') }}</th>
<th scope="col" class="shrink">{{ __('admin.pastes.columns.status') }}</th>
<th scope="col" class="shrink num">{{ __('admin.pastes.columns.size') }}</th>
<th scope="col" class="shrink">{{ __('admin.pastes.columns.created') }}</th>
</tr>
</thead>
<tbody>
@foreach ($pastes as $paste)
<tr>
<td class="c-pick" data-label="{{ __('admin.bulk.select') }}"><span class="v"><input type="checkbox" name="targets[]" value="{{ $paste->id }}" form="bulk" aria-label="{{ __('admin.bulk.select_target', ['target' => $paste->id]) }}"></span></td>
<td class="nowrap" data-label="{{ __('admin.pastes.columns.id') }}"><span class="v"><a href="{{ route('admin.pastes.show', ['id' => $paste->id]) }}"><code>{{ $paste->id }}</code></a></span></td>
<td data-label="{{ __('admin.pastes.columns.title') }}"><span class="v"><span class="clip" title="{{ Format::title($paste) }}"><bdi>{{ Format::title($paste) }}</bdi></span>@include('admin.partials.paste-props', ['paste' => $paste, 'short' => true])</span></td>
<td class="nowrap" data-label="{{ __('admin.pastes.columns.kind') }}"><span class="v"><x-paste-kind :paste="$paste" />@if ($paste->lang !== null && $paste->lang !== 'und') <code class="meta">{{ $paste->lang }}</code>@endif @if ($paste->dir === 'rtl') <code class="meta">{{ $paste->dir }}</code>@endif @if ($paste->display !== 'auto') <span class="tag">[{{ __('public.new.fields.display_'.$paste->display) }}]</span>@endif</span></td>
<td class="nowrap" data-label="{{ __('admin.pastes.columns.author') }}"><span class="v">@if ($paste->ownerName !== null)<x-name :user="$paste->ownerRef ?? null" :name="$paste->ownerName" :rank="$paste->ownerRank" context="admin" />@else<span class="meta">{{ __('admin.common.anonymous') }}</span>@endif</span></td>
<td class="nowrap" data-label="{{ __('admin.pastes.columns.visibility') }}"><span class="v">{{ __('public.visibility.'.$paste->visibility) }}</span></td>
<td class="nowrap" data-label="{{ __('admin.pastes.columns.status') }}"><span class="v">@include('admin.partials.paste-status', ['status' => $paste->status])</span></td>
<td class="num" data-label="{{ __('admin.pastes.columns.size') }}"><span class="v"><bdi>{{ Format::size($paste->sizeBytes) }}</bdi></span></td>
<td class="nowrap" data-label="{{ __('admin.pastes.columns.created') }}"><span class="v"><time datetime="{{ Format::iso($paste->createdAt) }}">{{ Format::time($paste->createdAt) }}</time></span></td>
</tr>
@endforeach
</tbody>
</x-table>
@include('admin.partials.bulk', ['kind' => 'paste', 'actions' => ($isAdmin ?? false) === true ? ['paste.hide', 'paste.remove', 'paste.restore', 'paste.purge'] : ['paste.hide', 'paste.remove', 'paste.restore']])
@else
<x-empty :text="__('admin.pastes.none')" />
@endif
<x-pager :next="$next" />
</div>
@endsection
