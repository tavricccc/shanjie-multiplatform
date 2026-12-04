using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Controls.Primitives;
using Microsoft.UI.Xaml.Media;
using Microsoft.UI.Xaml.Media.Imaging;
using Microsoft.UI.Xaml.Shapes;
using Shanjie_UI.Models;
namespace Shanjie_UI.Controls;

/// <summary>A row of bundled contributor portraits; the page makes no network request.</summary>
public sealed partial class ContributorsView : UserControl
{
    internal readonly List<Ellipse> Faces = [];

    public ContributorsView()
    {
        var faces = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 8 };
        foreach (var person in Contributors.Catalog.Contributors)
        {
            var portrait = new ImageBrush { ImageSource = new BitmapImage(person.Portrait) { DecodePixelWidth = 96 }, Stretch = Stretch.UniformToFill };
            var face = new Ellipse { Width = 32, Height = 32, Fill = portrait };
            var name = person.Role.Length > 0 ? $"{person.Name}（{person.Role}）" : person.Name;
            AutomationProperties.SetName(face, name);

            var identity = new Grid { ColumnSpacing = 10 };
            identity.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            identity.ColumnDefinitions.Add(new ColumnDefinition());
            identity.Children.Add(new Ellipse { Width = 48, Height = 48, Fill = portrait });
            var caption = new StackPanel { Spacing = 3, VerticalAlignment = VerticalAlignment.Center };
            caption.Children.Add(new TextBlock { Text = name, FontWeight = Microsoft.UI.Text.FontWeights.SemiBold, TextWrapping = TextWrapping.Wrap });
            caption.Children.Add(new TextBlock { Text = $"@{person.Login}", FontSize = 12, TextWrapping = TextWrapping.Wrap });
            Grid.SetColumn(caption, 1);
            identity.Children.Add(caption);

            var details = new StackPanel { MaxWidth = 280, Spacing = 8 };
            details.Children.Add(identity);
            if (person.Summary.Length > 0)
            {
                details.Children.Add(new TextBlock { Text = person.Summary, TextWrapping = TextWrapping.Wrap });
                AutomationProperties.SetHelpText(face, person.Summary);
            }
            var tip = new ToolTip
            {
                Content = details, Placement = PlacementMode.Bottom,
                Style = (Style)Application.Current.Resources["SjContributorToolTip"]
            };
            face.ActualThemeChanged += (owner, _) => tip.RequestedTheme = owner.ActualTheme;
            ToolTipService.SetToolTip(face, tip);
            Faces.Add(face);
            faces.Children.Add(face);
        }
        Content = faces;
    }
}
