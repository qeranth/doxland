@use('App\Core\Data\PhotoReview')
@use('App\View\AdminPhotos')
@use('App\View\Photos')
@extends('layouts.site')
@php
    $photoRow = ($photo ?? null) instanceof PhotoReview ? $photo : null;
    $photoSources = [];
    foreach (is_array($sources ?? null) ? $sources : [] as $photoVariant => $photoUrl) {
        if (is_string($photoVariant) && is_string($photoUrl)) {
            $photoSources[$photoVariant] = $photoUrl;
        }
    }
    $photoDisplay = $photoSources['display'] ?? Photos::fallback($photoSources);
@endphp

@section('title', __('admin.photos.title').' - '.__('admin.title'))
@section('robots', 'noindex, nofollow')

@push('scripts')
@vite('resources/ts/entries/admin.ts')
@endpush

@section('content')
<div class="panel">
@include('admin.partials.head', ['section' => 'photos'])
<p class="dm-back"><a href="{{ url('/admin/photos') }}">&lt;- {{ __('admin.photos.title') }}</a></p>
@if ($photoRow === null)
<p class="empty-box">{{ __('admin.photos.empty') }}</p>
@else
<h3>{{ __('admin.photos.reasons.'.AdminPhotos::reason($photoRow)) }}</h3>
@include('admin.partials.paste-summary', ['paste' => $photoRow->paste])
<div class="adm-photo-view">
@if ($photoDisplay !== null)
<img src="{{ $photoDisplay }}" width="{{ $photoRow->width }}" height="{{ $photoRow->height }}" alt="{{ $photoRow->alt !== '' ? $photoRow->alt : __('admin.photos.reasons.'.AdminPhotos::reason($photoRow)) }}" decoding="async">
@else
<p class="adm-ph-none">{{ __('public.photos.cannot_show') }}</p>
@endif
@if ($photoRow->alt !== '')
<p class="ph-caption" dir="auto">{{ $photoRow->alt }}</p>
@endif
</div>
@if (in_array($photoRow->state, ['pending', 'review', 'public'], true))
<div class="adm-forms">
<form method="post" action="{{ url('/admin/photos/'.$photoRow->paste->id.'/'.$photoRow->position.'/approve') }}" class="pform">
@csrf
<div class="fields">
@include('admin.partials.reason', ['prefix' => 'approve'])
<div class="after acts"><x-button :primary="true">{{ __('admin.photos.approve') }}</x-button></div>
</div>
</form>
<form method="post" action="{{ url('/admin/photos/'.$photoRow->paste->id.'/'.$photoRow->position.'/remove') }}" class="pform">
@csrf
<div class="fields">
@include('admin.partials.reason', ['prefix' => 'remove'])
<div class="after acts"><x-button :danger="true">{{ __('admin.photos.remove') }}</x-button></div>
</div>
</form>
</div>
@endif
@endif
</div>
@endsection
