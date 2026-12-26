import type { Routes } from '@angular/router';
import { adminOnly, signedIn, signedOut } from './core/auth';
import { Dashboard } from './dashboard/dashboard';
import { Login } from './login/login';

export const routes: Routes = [
  {
    path: 'login',
    title: 'Đăng nhập - MyLDRemote',
    component: Login,
    canActivate: [signedOut],
  },
  {
    path: '',
    canActivate: [signedIn],
    children: [
      { path: '', pathMatch: 'full', title: 'Máy ảo - MyLDRemote', component: Dashboard },
      {
        path: 'view/:id',
        title: 'Xem máy - MyLDRemote',
        loadComponent: () => import('./viewer/viewer').then((m) => m.Viewer),
      },
      {
        path: 'groups',
        title: 'Nhóm máy - MyLDRemote',
        loadComponent: () => import('./groups/groups').then((m) => m.GroupsPage),
      },
      {
        path: 'settings',
        title: 'Cài đặt - MyLDRemote',
        loadComponent: () => import('./settings/settings').then((m) => m.SettingsPage),
      },
      {
        path: 'admin',
        canActivate: [adminOnly],
        children: [
          {
            path: 'users',
            title: 'Người dùng - MyLDRemote',
            loadComponent: () => import('./admin/users').then((m) => m.Users),
          },
          {
            path: 'sessions',
            title: 'Phiên - MyLDRemote',
            loadComponent: () => import('./admin/sessions').then((m) => m.SessionsPage),
          },
          {
            path: 'audit',
            title: 'Nhật ký - MyLDRemote',
            loadComponent: () => import('./admin/audit').then((m) => m.Audit),
          },
        ],
      },
    ],
  },
  { path: '**', redirectTo: '' },
];
