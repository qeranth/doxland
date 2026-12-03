@use('App\Core\Data\PhotoReview')
@use('App\View\AdminPhotos')
@use('App\View\Rows')
@extends('layouts.site')
@php
    $photoRows = array_values(array_filter(Rows::items($items ?? []), static fn (mixed $row): bool => $row instanceof PhotoReview));
@endphp

@section('title', __('admin.photos.title').' - '.__('admin.title'))
@section('robots', 'noindex, nofollow')

@push('scripts')
@vite('resources/ts/entries/admin.ts')
@endpush

@section('content')
<div class="panel">
@include('admin.partials.head', ['section' => 'photos'])
<h3>{{ __('admin.photos.title') }}</h3>
@if ($photoRows === [])
<p class="empty-box">{{ __('admin.photos.empty') }}</p>
@else
<ol class="adm-photos">
@foreach ($photoRows as $photoRow)
@php($photoThumb = AdminPhotos::thumb($photoRow))
<li class="adm-photo">
<a class="adm-ph-tile" href="{{ url('/admin/photos/'.$photoRow->paste->id.'/'.$photoRow->position) }}">@if ($photoThumb !== null)<img src="{{ $photoThumb }}" width="{{ $photoRow->width }}" height="{{ $photoRow->height }}" alt="{{ __('admin.photos.reasons.'.AdminPhotos::reason($photoRow)) }}" @if ($loop->index >= 4) loading="lazy" @endif decoding="async">@else<span class="adm-ph-none">{{ __('admin.photos.reasons.'.AdminPhotos::reason($photoRow)) }}</span>@endif</a>
<p class="adm-summary">{{ __('admin.photos.reasons.'.AdminPhotos::reason($photoRow)) }} · <a href="{{ route('admin.pastes.show', ['id' => $photoRow->paste->id]) }}"><code>{{ $photoRow->paste->id }}</code></a> · <x-when :at="$photoRow->createdAt" /></p>
</li>
@endforeach
</ol>
@endif
<x-pager :next="$next ?? null" />
</div>
@endsection
