# Getting started

## Logging in

Open the address of Skipper in the browser, such as `https://scada.example.com:8443`, and log in
with your user name and password. When your plant uses Windows accounts, those are the name and
password of Windows.

- After five wrong passwords the name is locked for five minutes.
- **Log out** is next to your name, at the top right. On a shared PC, log out when you leave: every
  action is recorded under the name that is logged in.

## What you may do

| Role | May |
|---|---|
| Viewer | look at displays, alarms, trends and reports, and change nothing |
| Operator | operate as well: give commands, acknowledge alarms, fill in values |
| Engineer | build and manage as well: objects, displays, users, servers |

An engineer can make exceptions per person, see [Users and rights](users-and-rights.md).

## Finding your way

The button at the top left shows in which workspace you are. Click it to go to another one.

![The button at the top left opens the list of workspaces](../../images/workspaces.png)

| Workspace | For |
|---|---|
| Operation | see and operate the plant |
| Analysis | look back: trends, batches, events |
| Recipes | recipes and parameters of the PLC |
| Engineering | make objects, displays and scripts |
| Administration | servers, users and settings |

Next to the button are the screens of that workspace. You only see what you may open.

## Taking the tour

Click **Tour** at the bottom left. Choose *This screen* or *Skipper in general*. The screen turns
grey, except for the part that the explanation is about.

![The tour points at the menu of the demo plant](../../images/tour.png)

- **Next** and **Previous**, or the arrow keys, take you through the steps. **Skip** or Esc stops.
- You only see steps about what you may use yourself.
- The tour never operates anything. The alarm line stays in view, and a new alarm stops the tour.

## What every screen has

- **Alarm line** below the bar: the newest alarm. See [Alarms](alarms.md).
- **Name of the environment** at the top right, such as *Production* or *Simulation*. Check it
  before you operate.
- **?** or **F1**: help about this screen, in a tab of its own.
- **Camera** or **F8**: a [screenshot](messages-and-screenshots.md).
- **Language**: your choice is remembered in this browser.

## Changing your password

Open `/users`, choose **Change my password** and type the current one and the new one, of at least
8 characters. A Windows password you change in Windows.
