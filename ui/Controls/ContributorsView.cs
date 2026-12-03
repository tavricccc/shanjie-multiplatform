using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using Microsoft.UI.Xaml.Media.Imaging;
using Shanjie_UI.Models;
namespace Shanjie_UI.Controls;

/// <summary>A row of bundled contributor portraits; the page makes no network request.</summary>
public sealed partial class ContributorsView : UserControl
{
    internal readonly List<Microsoft.UI.Xaml.Shapes.Ellipse> Faces = [];

    public ContributorsView()
    {
        var faces = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 8 };
        foreach (var person in Contributors.Catalog.Contributors)
        {
            var face = new Microsoft.UI.Xaml.Shapes.Ellipse { Width = 32, Height = 32,
                Fill = new ImageBrush { ImageSource = new BitmapImage(person.Portrait) { DecodePixelWidth = 64 }, Stretch = Stretch.UniformToFill } };
            AutomationProperties.SetName(face, person.Role.Length > 0 ? $"{person.Name}（{person.Role}）" : person.Name);
            Faces.Add(face);
            faces.Children.Add(face);
        }
        Content = faces;
    }
}
