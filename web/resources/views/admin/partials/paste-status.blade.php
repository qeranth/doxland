@use('App\Core\Data\PasteMeta')
@php
    $known = in_array($status, PasteMeta::STATUSES, true);
@endphp
<span @class(['state', 'state-'.$status => $known, 'tag-danger' => $status !== 'active'])>{{ $known ? __('admin.pastes.statuses.'.$status) : $status }}</span>
