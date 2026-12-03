@use('App\View\Format')
@use('Carbon\CarbonImmutable')
@use('Carbon\Exceptions\InvalidFormatException')
@extends('layouts.site')

@section('title', __('admin.audit.title').' - '.__('admin.title'))
@section('robots', 'noindex, nofollow')

@push('scripts')
@vite('resources/ts/entries/admin.ts')
@endpush

@section('content')
<div class="panel">
@include('admin.partials.head', ['section' => 'audit'])
<h3>{{ __('admin.audit.title') }} / {{ __('admin.audit.web') }}</h3>
@include('admin.audit.partials.tabs', ['current' => 'web'])
<p>{{ __('admin.audit.web_text') }}</p>
@include('admin.partials.chain', ['entries' => $entries, 'oldest' => $next === null, 'result' => $result])
<form method="post" action="{{ route('admin.audit.verify') }}" class="pform">
@csrf
<div class="acts"><x-button>{{ __('admin.audit.verify') }}</x-button><span class="hint">{{ __('admin.audit.verify_hint') }}</span></div>
</form>
@if ($entries !== [])
<x-table :rows="count($entries)" :caption="__('admin.audit.web')" class="stack audit">
<thead>
<tr>
<th scope="col" class="shrink num">{{ __('admin.audit.columns.seq') }}</th>
<th scope="col" class="shrink">{{ __('admin.audit.columns.at') }}</th>
<th scope="col" class="shrink">{{ __('admin.audit.columns.actor') }}</th>
<th scope="col" class="shrink">{{ __('admin.audit.columns.action') }}</th>
<th scope="col" class="shrink">{{ __('admin.audit.columns.target') }}</th>
<th scope="col" class="shrink">{{ __('admin.audit.columns.hash') }}</th>
</tr>
</thead>
@foreach ($entries as $entry)
@php
    try {
        $when = CarbonImmutable::createFromFormat('Y-m-d\TH:i:s.u\Z', $entry->at, 'UTC');
    } catch (InvalidFormatException) {
        $when = null;
    }
    $older = $entries[$loop->index + 1] ?? null;
    $broken = $older !== null && ! hash_equals($older->hash, $entry->prevHash);
    $details = $entry->detailsText();
@endphp
<tbody @class(['broken' => $broken])>
<tr>
<td class="num" data-label="{{ __('admin.audit.columns.seq') }}"><span class="v">{{ Format::number($entry->seq) }}</span></td>
<td class="nowrap" data-label="{{ __('admin.audit.columns.at') }}"><span class="v">@if ($when instanceof CarbonImmutable)<time datetime="{{ Format::iso($when) }}" title="{{ $entry->at }}">{{ Format::time($when) }}</time>@else<code>{{ $entry->at }}</code>@endif</span></td>
<td class="nowrap" data-label="{{ __('admin.audit.columns.actor') }}"><span class="v">{{ $entry->actorUsername }}</span></td>
<td class="nowrap" data-label="{{ __('admin.audit.columns.action') }}"><span class="v"><code>{{ $entry->action }}</code></span></td>
<td class="nowrap" data-label="{{ __('admin.audit.columns.target') }}"><span class="v">{{ $entry->targetType }} <code title="{{ $entry->targetId }}">{{ mb_strlen($entry->targetId) > 14 ? mb_substr($entry->targetId, 0, 12).'…' : $entry->targetId }}</code></span></td>
<td class="nowrap" data-label="{{ __('admin.audit.columns.hash') }}"><span class="v"><code title="{{ $entry->hash }}">{{ substr($entry->hash, 0, 12) }}</code>@if ($broken) <span class="tag-danger" title="{{ __('admin.audit.row_broken') }}">[!]</span>@endif</span></td>
</tr>
<tr class="sub">
<td aria-hidden="true"></td>
<td colspan="5" data-label="{{ __('admin.audit.columns.details') }}"><span class="v"><span class="sr-only">{{ __('admin.audit.columns.details') }}:</span> @if ($details === '')<span class="meta">-</span>@else<span class="note" dir="ltr">{{ $details }}</span>@endif</span></td>
</tr>
</tbody>
@endforeach
</x-table>
@else
<p class="empty-box">{{ __('admin.audit.none') }}</p>
@endif
@if ($next !== null || request()->routeIs('admin.audit.before'))
<nav class="pager" aria-label="{{ __('common.pager.label') }}">@if (request()->routeIs('admin.audit.before'))<a href="{{ route('admin.audit') }}">[&nbsp;{{ __('admin.audit.newest') }}&nbsp;]</a> @endif @if ($next !== null)<a href="{{ $next }}" rel="next">[&nbsp;{{ __('admin.audit.older') }}&nbsp;]</a>@endif</nav>
@endif
</div>
@endsection
